//! The GPU backend: [`RenderBackend`] on wgpu, so the same renderer runs on
//! Direct3D 12 or Vulkan on Windows (and Vulkan or Metal elsewhere).
//!
//! Draws are recorded during a frame and encoded into one render pass at
//! [`end_frame`](RenderBackend::end_frame), in the order they were
//! submitted; the [`DrawQueue`](crate::DrawQueue) has already sorted them.
//! Pipelines are built on first use per vertex layout, topology and blend
//! state, with a vertex stage generated for the layout (see `shader`).
//!
//! Conventions, matching Direct3D 9 so engine data needs no conversion:
//! clockwise front faces, `+y` up, texture `v` down. Depth is reversed
//! (near 1, far 0) with a 32-bit float buffer; see [`View`].
//!
//! # Provenance
//!
//! Clean-room. Written against wgpu's public API and general rendering
//! practice; nothing here comes from the original executable.

mod batch;
mod blob;
pub mod pick;
mod post;
mod shader;
mod shadow;
mod submit;
pub mod timer;
pub mod work;

use std::collections::HashMap;

use crate::fasthash::FastMap;

use ::wgpu::util::DeviceExt;
use m2_math::glam::{Mat4, Vec3};

use crate::backend::{
    BackendError, BlobBox, DrawCall, Geometry, LiveBuffers, POINT_LIGHTS, RenderBackend, Topology,
    View,
};
use crate::buffer::{
    IndexBufferDesc, IndexBufferHandle, IndexFormat, RawHandle, SkinHandle, VertexBufferDesc,
    VertexBufferHandle, VertexFormat, VertexLayout,
};
use crate::frustum::Frustum;
use crate::key::MaterialId;
use crate::texture::{BlendMode, MaterialDesc, TextureDesc, TextureFormat, TextureHandle};

pub use ::wgpu;
pub use shadow::Schedule as ShadowSchedule;

/// Bytes of a draw's uniforms: its world matrix, then the first palette
/// matrix and the palette length, then the same for its instances, then
/// its texture coordinate offset (and the opacity in place of its
/// material's, negative for none), then its tint, then its direct light
/// colour, its highlight, ambient and emitted colours in place of its
/// material's (w 1 when given), then its texture transform's two rows
/// (the first's w 1 when given). The frame's draws lie one after another
/// in one storage buffer, and each instance drawn has a slot (the draw's
/// index and its instance's) in another: a draw is drawn with its first
/// slot as its first instance, so its vertices find their uniforms from
/// the instance index, and no bind group changes between draws. Binding
/// one per draw cost the CPU about 8 ms a frame of 10,000 draws.
const DRAW_UNIFORM_SIZE: u64 = 208;
/// Bytes of an instance's slot: its draw's index and its own.
const SLOT_SIZE: u64 = 8;
/// Bone matrices the palette buffer starts with.
const INITIAL_PALETTE: u64 = 1024;
/// Metres from the camera by which a detail map has faded out.
const DETAIL_FADE: f32 = 80.0;
/// Metres from the camera where ground's colour map starts to take over
/// from its tiled layers, and over how many metres. The game passes these
/// to its terrain shaders from code; these values are a guess.
const GROUND_MAP_START: f32 = 80.0;
const GROUND_MAP_LENGTH: f32 = 170.0;
/// Where ground's detail map starts to fade out, and over how many metres
/// (also a guess).
const GROUND_DETAIL_START: f32 = 15.0;
const GROUND_DETAIL_LENGTH: f32 = 35.0;
/// Where ground's colour map takes over and its detail fades, and the
/// detail's strength: `[map start, map length, detail start, detail
/// length, detail gain]`. `M2_GROUND_FIT=a/b/c/d/e` replaces them to test
/// against footage (any prefix).
fn ground_fit() -> [f32; 5] {
    static FIT: std::sync::OnceLock<[f32; 5]> = std::sync::OnceLock::new();
    *FIT.get_or_init(|| {
        let mut fit = [
            GROUND_MAP_START,
            GROUND_MAP_LENGTH,
            GROUND_DETAIL_START,
            GROUND_DETAIL_LENGTH,
            1.0,
        ];
        if let Ok(v) = std::env::var("M2_GROUND_FIT") {
            for (slot, x) in fit.iter_mut().zip(v.split('/')) {
                if let Ok(x) = x.trim().parse::<f32>() {
                    *slot = x;
                }
            }
        }
        fit
    })
}
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The clouds' mass map holds one byte a texel, as the game's does
/// (0x821CE450).
const CLOUD_MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// How far water looks for the scene it mirrors (metres; inferred: far
/// enough for the hills across a bay). `M2_SEA_MIRROR_REACH` sets it.
const SEA_MIRROR_REACH: f32 = 600.0;
/// The cosine of the sun disc's angular radius: the game draws a 64-sided
/// disc of radius 0.8 at 16 m along the sun's way (from the 360 code: the
/// disc built at 0x821D0538, placed and scaled at 0x821D0A28), about
/// 2.86 degrees. Taken as a circle (its sides lie within 0.12% of it).
const SUN_DISC_COS: f32 = 0.998_752_3;

/// A generational slot map, as in the null backend.
#[derive(Debug)]
struct Slots<T> {
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
    live: usize,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }
}

impl<T> Slots<T> {
    fn insert(&mut self, value: T) -> RawHandle {
        self.live += 1;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.1 = Some(value);
            RawHandle {
                index,
                generation: slot.0,
            }
        } else {
            let index = u32::try_from(self.slots.len()).expect("more than u32::MAX resources");
            self.slots.push((0, Some(value)));
            RawHandle {
                index,
                generation: 0,
            }
        }
    }

    fn get(&self, h: RawHandle) -> Result<&T, BackendError> {
        self.slots
            .get(h.index as usize)
            .filter(|s| s.0 == h.generation)
            .and_then(|s| s.1.as_ref())
            .ok_or_else(|| BackendError::InvalidHandle(format!("{h:?}")))
    }

    fn get_mut(&mut self, h: RawHandle) -> Result<&mut T, BackendError> {
        self.slots
            .get_mut(h.index as usize)
            .filter(|s| s.0 == h.generation)
            .and_then(|s| s.1.as_mut())
            .ok_or_else(|| BackendError::InvalidHandle(format!("{h:?}")))
    }

    fn remove(&mut self, h: RawHandle) -> Result<T, BackendError> {
        let slot = self
            .slots
            .get_mut(h.index as usize)
            .filter(|s| s.0 == h.generation && s.1.is_some())
            .ok_or_else(|| BackendError::InvalidHandle(format!("{h:?}")))?;
        let value = slot.1.take().expect("checked above");
        slot.0 = slot.0.wrapping_add(1);
        self.free.push(h.index);
        self.live -= 1;
        Ok(value)
    }
}

#[derive(Debug)]
struct VertexBuffer {
    desc: VertexBufferDesc,
    /// Its layout's number among the backend's ([`Layouts`]).
    layout: LayoutId,
    /// Where its vertices are: a range of a shared page ([`Pool`]).
    range: Range,
    /// Its first vertex's number in the page (its offset over its
    /// stride), added to every draw's vertices.
    base_vertex: u32,
    /// A sphere around its positions (object space), for shadow culling;
    /// `None` when unknown (casts everywhere).
    bounds: Option<(Vec3, f32)>,
}

#[derive(Debug)]
struct IndexBuffer {
    desc: IndexBufferDesc,
    /// Where its indices are: a range of a shared page ([`Pool`]).
    range: Range,
    /// Its first index's number in the page, added to every draw's.
    first_index: u32,
    /// CPU copy, so writes not aligned to 4 bytes (odd runs of 16-bit
    /// indices) can be widened to an aligned upload.
    shadow: Vec<u8>,
}

/// Bytes in a page of a [`Pool`] (a buffer bigger than this has a page
/// of its own).
const PAGE_BYTES: u64 = 16 << 20;

/// The free byte ranges of one page, taken first fit and merged again as
/// they come back.
#[derive(Debug, Clone, PartialEq)]
struct FreeRanges {
    size: u64,
    /// (offset, length), by offset, none touching.
    free: Vec<(u64, u64)>,
}

impl FreeRanges {
    fn new(size: u64) -> Self {
        Self {
            size,
            free: vec![(0, size)],
        }
    }

    /// The offset of `len` free bytes starting at a multiple of `align`.
    fn take(&mut self, len: u64, align: u64) -> Option<u64> {
        for i in 0..self.free.len() {
            let (at, n) = self.free[i];
            let start = at.next_multiple_of(align);
            if start + len > at + n {
                continue;
            }
            let (before, after) = (start - at, at + n - (start + len));
            match (before, after) {
                (0, 0) => {
                    self.free.remove(i);
                }
                (0, _) => self.free[i] = (start + len, after),
                (_, 0) => self.free[i] = (at, before),
                _ => {
                    self.free[i] = (at, before);
                    self.free.insert(i + 1, (start + len, after));
                }
            }
            return Some(start);
        }
        None
    }

    /// Gives `len` bytes at `at` back.
    fn give(&mut self, at: u64, len: u64) {
        let i = self.free.partition_point(|&(o, _)| o < at);
        self.free.insert(i, (at, len));
        // Merged with the next, then the previous.
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free[i + 1].1;
            self.free.remove(i + 1);
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free[i].1;
            self.free.remove(i);
        }
    }

    /// Nothing in it is taken.
    fn is_empty(&self) -> bool {
        self.free == [(0, self.size)]
    }
}

/// Where a buffer's bytes are in a [`Pool`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    /// Its page's number, unique among all pools' pages (passes compare
    /// it to see whether the bound page changes).
    page: u32,
    offset: u64,
    len: u64,
}

/// Shared pages for buffers of one kind (vertices of one stride, indices
/// of one format), so a pass binds a page once for many draws, which
/// draw at their range's base vertex and first index.
///
/// Every mesh once had a buffer of its own, and a 1440p frame bound a
/// vertex and an index buffer some 2,000 times each; with pages it binds
/// a few. Their bytes, and so what is drawn, are as before.
#[derive(Debug)]
struct Pool {
    usage: wgpu::BufferUsages,
    pages: Vec<(u32, wgpu::Buffer, FreeRanges)>,
}

impl Pool {
    fn new(usage: wgpu::BufferUsages) -> Self {
        Self {
            usage,
            pages: Vec::new(),
        }
    }

    /// Room for `len` bytes at a multiple of `align`, in a page with room
    /// or a new one (numbered from `next_page`).
    fn take(&mut self, device: &wgpu::Device, next_page: &mut u32, len: u64, align: u64) -> Range {
        let len = len.next_multiple_of(4).max(4);
        for (page, _, free) in &mut self.pages {
            if let Some(offset) = free.take(len, align) {
                return Range {
                    page: *page,
                    offset,
                    len,
                };
            }
        }
        let size = PAGE_BYTES.max(len.next_multiple_of(align));
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("buffer page"),
            size,
            usage: self.usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut free = FreeRanges::new(size);
        let offset = free.take(len, align).expect("a new page has room");
        let page = *next_page;
        *next_page += 1;
        self.pages.push((page, buffer, free));
        Range { page, offset, len }
    }

    /// Gives `range` back, dropping its page once empty (keeping one).
    fn give(&mut self, range: Range) {
        let Some(i) = self.pages.iter().position(|p| p.0 == range.page) else {
            return;
        };
        self.pages[i].2.give(range.offset, range.len);
        if self.pages[i].2.is_empty() && self.pages.len() > 1 {
            let (_, buffer, _) = self.pages.remove(i);
            // A frame on its way may use it still: dropped, not destroyed.
            drop(buffer);
        }
    }

    fn buffer(&self, page: u32) -> Option<&wgpu::Buffer> {
        self.pages.iter().find(|p| p.0 == page).map(|p| &p.1)
    }
}

/// The least common multiple of `a` and `b` (both above 0).
fn lcm(a: u64, b: u64) -> u64 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}

/// Bytes an index of `format` takes.
fn index_bytes(format: IndexFormat) -> u64 {
    match format {
        IndexFormat::U16 => 2,
        IndexFormat::U32 => 4,
    }
}

#[derive(Debug)]
struct Texture {
    view: wgpu::TextureView,
    /// Its mips' bytes, as uploaded.
    bytes: u64,
}

#[derive(Debug)]
struct Material {
    desc: MaterialDesc,
    /// Its record's place in the material buffer ([`Materials`]).
    slot: u32,
    /// The places in the texture array its maps hold ([`TextureSlots`]),
    /// in [`MaterialUniforms`]' order: base, detail, specular, normal,
    /// then the four ground layers.
    textures: [u32; 8],
}

/// Most textures a frame's materials can use at once: the size of the
/// texture array they are drawn with ([`TextureSlots`]), where the GPU
/// allows an array that long (see [`texture_capacity`]).
const MAX_TEXTURES: u32 = 1 << 16;

/// The texture array's length on a GPU whose binding arrays hold at most
/// `limit` elements a stage (textures and samplers together):
/// [`MAX_TEXTURES`], or fewer on a GPU that allows fewer (phones; wgpu
/// takes the least of Vulkan's update-after-bind limits).
fn texture_capacity(limit: u32) -> u32 {
    MAX_TEXTURES
        .min(limit.saturating_sub(SAMPLERS as u32))
        .max(1)
}

/// The places textures hold in the texture array every material draws
/// from, kept while any material uses them. Place 0 is the white
/// stand-in for a map a material has not got. A texture destroyed while
/// a material still uses it keeps its place (and its GPU memory) until
/// the last such material goes, as a material's own bind group kept it
/// before.
///
/// Every material once had a group of its uniforms and eleven textures
/// and samplers, and a 1440p frame switched material some 5,300 times;
/// wgpu's cost to set a group grows with its entries, so switching now
/// sets a one-entry group at another offset (see `Materials`) while the
/// textures are bound once a pass.
#[derive(Debug)]
struct TextureSlots<V> {
    /// Per place: its texture, view and the materials' holds on it.
    slots: Vec<Option<(Option<TextureHandle>, V, u32)>>,
    /// The array's length: the most places there are.
    capacity: u32,
    by_handle: FastMap<TextureHandle, u32>,
    free: Vec<u32>,
    /// A place was given a new texture since the array was last bound.
    changed: bool,
}

impl<V: Clone> TextureSlots<V> {
    fn new(white: V, capacity: u32) -> Self {
        Self {
            slots: vec![Some((None, white, u32::MAX))],
            capacity,
            by_handle: FastMap::default(),
            free: Vec::new(),
            changed: true,
        }
    }

    /// `handle`'s place (0 for none), giving it one if new, with one more
    /// hold on it.
    fn acquire(&mut self, handle: Option<TextureHandle>, view: impl FnOnce() -> V) -> u32 {
        let Some(handle) = handle else {
            return 0;
        };
        if let Some(&slot) = self.by_handle.get(&handle) {
            if let Some(Some(entry)) = self.slots.get_mut(slot as usize) {
                entry.2 += 1;
            }
            return slot;
        }
        if self.free.is_empty() && self.slots.len() >= self.capacity as usize {
            // The array is full: drawn with the stand-in (never seen at
            // the full length: a frame holds a few thousand).
            eprintln!(
                "textures: more than {} in use, one drawn white",
                self.capacity
            );
            return 0;
        }
        let entry = Some((Some(handle), view(), 1));
        let slot = match self.free.pop() {
            Some(slot) => {
                self.slots[slot as usize] = entry;
                slot
            }
            None => {
                self.slots.push(entry);
                (self.slots.len() - 1) as u32
            }
        };
        self.by_handle.insert(handle, slot);
        self.changed = true;
        slot
    }

    /// Lets go of one hold on place `slot`, freeing it with the last.
    fn release(&mut self, slot: u32) {
        if slot == 0 {
            return;
        }
        let Some(cell) = self.slots.get_mut(slot as usize) else {
            return;
        };
        if let Some(entry) = cell {
            entry.2 -= 1;
            if entry.2 == 0 {
                if let Some(h) = entry.0 {
                    self.by_handle.remove(&h);
                }
                *cell = None;
                self.free.push(slot);
            }
        }
    }

    /// The view at each place, the stand-in in free ones.
    fn views(&self) -> Vec<&V> {
        let white = &self.slots[0].as_ref().expect("place 0 is never freed").1;
        self.slots
            .iter()
            .map(|s| s.as_ref().map_or(white, |e| &e.1))
            .collect()
    }
}

/// Every material's [`MaterialUniforms`] in one uniform buffer, each at
/// its place's offset; place 0 is the default material (drawn for a
/// material not set).
#[derive(Debug)]
struct Materials {
    records: Vec<MaterialUniforms>,
    free: Vec<u32>,
    /// Bytes from one record to the next.
    stride: u64,
    buffer: wgpu::Buffer,
    /// Group 4: the buffer, bound once a pass; a draw names its record.
    group: wgpu::BindGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BlendKind {
    Opaque,
    Masked,
    Translucent,
    Additive,
    /// An opaque or cut-out draw part faded away (`DrawCall::tint`).
    Fading,
}

impl From<BlendKind> for crate::PipelineBlend {
    fn from(b: BlendKind) -> Self {
        match b {
            BlendKind::Opaque => Self::Opaque,
            BlendKind::Masked => Self::Masked,
            BlendKind::Translucent => Self::Translucent,
            BlendKind::Additive => Self::Additive,
            BlendKind::Fading => Self::Fading,
        }
    }
}

impl From<crate::PipelineBlend> for BlendKind {
    fn from(b: crate::PipelineBlend) -> Self {
        match b {
            crate::PipelineBlend::Opaque => Self::Opaque,
            crate::PipelineBlend::Masked => Self::Masked,
            crate::PipelineBlend::Translucent => Self::Translucent,
            crate::PipelineBlend::Additive => Self::Additive,
            crate::PipelineBlend::Fading => Self::Fading,
        }
    }
}

/// A vertex layout's number among the backend's ([`Layouts`]):
/// pipeline keys hold it rather than the layout, so a draw's key is
/// copied and hashed without the layout's list of elements (a heap copy
/// and a long hash for each draw, twice when it casts a shadow, and a
/// hash for each draw in the glow pass: 6 ms of a 1440p frame's CPU in
/// the bench).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct LayoutId(u32);

/// The vertex layouts of the buffers made so far, each once, numbered
/// in the order first seen.
#[derive(Debug, Default)]
struct Layouts {
    all: Vec<VertexLayout>,
    ids: HashMap<VertexLayout, LayoutId>,
}

impl Layouts {
    /// `layout`'s number, numbering it if new.
    fn id(&mut self, layout: &VertexLayout) -> LayoutId {
        if let Some(&id) = self.ids.get(layout) {
            return id;
        }
        let id = LayoutId(self.all.len() as u32);
        self.all.push(layout.clone());
        self.ids.insert(layout.clone(), id);
        id
    }

    /// The layout numbered `id`.
    fn get(&self, id: LayoutId) -> &VertexLayout {
        &self.all[id.0 as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PipelineKey {
    layout: LayoutId,
    topology: Topology,
    strip_index: Option<IndexFormat>,
    blend: BlendKind,
    double_sided: bool,
    depth_bias: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniforms {
    view_proj: [f32; 16],
    eye: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    sky: [f32; 4],
    ambient_cube: [[f32; 4]; 6],
    rim: [f32; 4],
    /// xyz: the way the camera looks, w: seconds since the backend
    /// started (waves).
    view_dir: [f32; 4],
    /// World to each shadow cascade's clip space.
    shadow: [[f32; 16]; shadow::CASCADES],
    /// View depth where each cascade ends (all 0: no shadows).
    shadow_splits: [f32; 4],
    /// Metres per shadow texel in each cascade.
    shadow_texels: [f32; 4],
    /// Clip space back to the world.
    inv_view_proj: [f32; 16],
    /// Haze: Rayleigh scattering, the Mie phase function's g; Mie
    /// scattering, in-scattering multiplier; extinction multiplier and the
    /// two scale heights.
    rayleigh: [f32; 4],
    mie: [f32; 4],
    scatter: [f32; 4],
    /// Clouds: the deck's underside over the eye, its thickness, repeats of
    /// the mass map a metre, and whether there are any; then their light:
    /// the phase's g and scale, how far the tone goes to the sun's colour,
    /// and how fast they darken with mass.
    clouds: [f32; 4],
    cloud_light: [f32; 4],
    /// The water's depth colour map: four stops, and whether it is set
    /// and the metres at its end.
    water_ramp: [[f32; 4]; 4],
    water_depth: [f32; 4],
    /// The clouds' own colour.
    cloud_tone: [f32; 4],
    /// The game's haze layers, `(force, 1 / limit)` each (all 0: off).
    haze_layers: [f32; 4],
    /// The clouds' mass to opacity ([`crate::Clouds::opacity_ramp`]).
    cloud_opacity: [f32; 4],
    /// y: scale on searchlight beams' alpha, z: ground summed in linear
    /// light.
    surface: [f32; 4],
    /// y: a sky stage to paint alone (`M2_SKY_DEBUG`).
    sky_fit: [f32; 4],
    /// Trial scales on the sea's sun glint: x on its strength
    /// (`M2_GLINT_GAIN`), y its power in place of the material's
    /// (`M2_GLINT_POWER`, 0: the dusk power), z the least share of each
    /// wave kept however far (`M2_WAVE_KEEP`), w the night ramp's alpha.
    glint_fit: [f32; 4],
    /// xy: the clouds' fade with distance ([`crate::Clouds::fade`]).
    cloud_fade: [f32; 4],
    /// Water mirroring the scene drawn before it: x 1 to mirror it
    /// (`M2_SEA_MIRROR=off`: 0), y scale on what it mirrors
    /// (`M2_SEA_MIRROR=<x>`, 1 by default), z the farthest it looks
    /// (metres).
    mirror: [f32; 4],
    /// Point lights, two rows each: position and inner reach; colour and
    /// outer reach ([`PointLight`]).
    lights: [[f32; 4]; 2 * POINT_LIGHTS],
    /// x: how many of them.
    light_info: [f32; 4],
    /// The sun's disc: rgb its colour (display values, black for none),
    /// w the cosine of its angular radius ([`SUN_DISC_COS`]).
    sun_disc: [f32; 4],
}

/// What a shadow pipeline depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ShadowKey {
    layout: LayoutId,
    topology: Topology,
    strip_index: Option<IndexFormat>,
    /// Alpha-tested: runs a fragment stage to cut out.
    masked: bool,
}

/// How a draw casts sun shadows.
#[derive(Debug)]
struct Caster {
    pipeline: ShadowKey,
    /// World-space sphere around it; `None` casts into every cascade.
    sphere: Option<(Vec3, f32)>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialUniforms {
    color: [f32; 4],
    params: [f32; 4],
    /// x: detail tiles per metre (0: none), y: distance it fades out by,
    /// z: soft edge, w: ground layers.
    detail: [f32; 4],
    /// rgb: highlight colour (0: none), a: exponent.
    specular: [f32; 4],
    /// x: specular map, y: normal map, z: normal x in alpha, w: ground.
    maps: [f32; 4],
    direct: [f32; 4],
    ambient: [f32; 4],
    /// Colour map takeover start and 1 / length, detail fade start and
    /// 1 / length; on anything but ground, the depth its alpha is gone at
    /// and 1 / the depth it goes over (0: it doesn't).
    ground: [f32; 4],
    /// Per ground layer, the u row then the v row (world space).
    layer_uv: [[f32; 4]; 8],
    /// rgb: emitted colour (0: none), w: from the specular map's slot.
    emissive: [f32; 4],
    /// x: reflection strength (0: none), y: Fresnel reflectance facing
    /// the eye (negative: none), z: takes the rim light.
    reflection: [f32; 4],
    /// x: open water.
    water: [f32; 4],
    /// Its maps' places in the texture array: base, detail, specular,
    /// normal ([`TextureSlots`]).
    tex: [u32; 4],
    /// Its ground layers' places.
    layer_tex: [u32; 4],
    /// x: its base map's sampler ([`sampler_index`]), y: its base map's
    /// mip LOD bias (f32 bits), z: the material's own `clamp`.
    samp: [u32; 4],
}

/// Samplers in the material maps' group: four filters, each with u and v
/// repeating or clamped (see [`sampler_index`]).
const SAMPLERS: usize = 16;
/// Filters: linear with linear mips (the default), linear with the nearest
/// mip, point with no mips, and linear with no mips.
const SAMPLE_LINEAR: usize = 0;
const SAMPLE_NEAREST_MIP: usize = 1;
const SAMPLE_POINT: usize = 2;
const SAMPLE_BASE_MAP: usize = 3;

/// The sampler a material's base map takes, as the 360 sets it from the
/// texture header's flags when it binds it (0x82203958): 0x01 point with
/// no mips, else 0x80 linear with no mips (and anisotropic, which no
/// texture asks for), else 0x40 the nearest mip, else linear mips; 0x02 and
/// 0x04 clamp u and v. The material's own `clamp` (terrain) clamps both.
fn sampler_index(desc: &MaterialDesc) -> u32 {
    let f = desc.texture_flags;
    let filter = if f & 0x01 != 0 {
        SAMPLE_POINT
    } else if f & 0x80 != 0 {
        SAMPLE_BASE_MAP
    } else if f & 0x40 != 0 {
        SAMPLE_NEAREST_MIP
    } else {
        SAMPLE_LINEAR
    };
    let u = desc.clamp || f & 0x02 != 0;
    let v = desc.clamp || f & 0x04 != 0;
    (filter * 4 + usize::from(v) * 2 + usize::from(u)) as u32
}

/// The material maps' group layout: the texture array, then every sampler
/// [`sampler_index`] can pick.
fn maps_layout_entries(textures: u32) -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        wgpu::BindGroupLayoutEntry {
            count: std::num::NonZeroU32::new(textures),
            ..texture_entry(0)
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: std::num::NonZeroU32::new(SAMPLERS as u32),
        },
    ]
}

/// A material record as the GPU gets it: as built, or (`earlier`) naming
/// the earlier samplers' repeating or clamped one and no LOD bias.
fn sampled(mut r: MaterialUniforms, earlier: bool) -> MaterialUniforms {
    if earlier {
        r.samp[0] = if r.samp[2] != 0 { 3 } else { 0 };
        r.samp[1] = 0.0f32.to_bits();
    }
    r
}

/// A 2D float texture binding visible to the fragment stage.
fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// A frame between `begin_frame` and `end_frame`.
/// An [`OpenFrame`]'s lists kept between frames.
type Spare = (Vec<RecordedDraw>, Vec<u8>, Vec<[u32; 2]>, Vec<[f32; 16]>);

#[derive(Debug)]
struct OpenFrame {
    view: View,
    /// The view's sides, for the draws out of it.
    frustum: Frustum,
    draws: Vec<RecordedDraw>,
    /// Per-draw uniforms, [`DRAW_UNIFORM_SIZE`] bytes each.
    uniforms: Vec<u8>,
    /// Per instance drawn: its draw's index and its own.
    slots: Vec<[u32; 2]>,
    /// Bone matrices set with `set_skin`, column-major.
    palette: Vec<[f32; 16]>,
    /// The dark patches to lay over the solid world.
    blobs: Vec<BlobBox>,
}

#[derive(Debug)]
struct RecordedDraw {
    pipeline: PipelineKey,
    vertex_buffer: VertexBufferHandle,
    geometry: Geometry,
    material: MaterialId,
    /// Instances drawn (1 when not instanced).
    instances: u32,
    /// Its first instance's slot in the frame's slots: the first instance
    /// it is drawn with.
    first_slot: u32,
    caster: Option<Caster>,
    /// Its light goes into the glow layer: its material is a beam
    /// ([`MaterialDesc::beam`]) or it blends on display values
    /// ([`SurfaceOverride::display_blend`](crate::SurfaceOverride::display_blend)).
    beam: bool,
    /// Any of it may be in view; if not, it only casts shadows.
    seen: bool,
    /// Which model of the frame it is of ([`RenderBackend::next_model`]).
    model: u32,
}

impl RecordedDraw {
    /// Drawn part faded away, its model's depth laid first.
    fn fades(&self) -> bool {
        self.seen && self.pipeline.blend == BlendKind::Fading
    }
}

/// The depth buffer and its copy for water, with a copy of the colour
/// drawn before water for it to mirror.
#[derive(Debug)]
struct DepthTargets {
    depth: wgpu::Texture,
    view: wgpu::TextureView,
    scene: wgpu::Texture,
    color: wgpu::Texture,
    group: wgpu::BindGroup,
}

/// Where frames go.
#[derive(Debug)]
enum Target {
    Window {
        /// None while the app is in the background (Android takes the
        /// window's surface away; [`WgpuBackend::suspend`]).
        surface: Option<wgpu::Surface<'static>>,
        config: wgpu::SurfaceConfiguration,
        /// To make the surface again on coming back
        /// ([`WgpuBackend::resume`]).
        instance: wgpu::Instance,
    },
    Offscreen {
        texture: wgpu::Texture,
        format: wgpu::TextureFormat,
    },
}

/// Which GPU and API the backend ended up on.
#[derive(Clone, Debug)]
pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
}

/// [`RenderBackend`] on wgpu.
#[derive(Debug)]
pub struct WgpuBackend {
    /// Sends each frame's commands off, and holds the writes made
    /// meanwhile. First, so that it is dropped before the surface.
    submitter: submit::Submitter,
    /// The frame's draw arguments, where the draws come from a buffer.
    indirect: Option<batch::Indirect>,
    /// A copy of the next window frame is asked for
    /// ([`request_capture`](Self::request_capture)), and the last one taken.
    capture_wanted: bool,
    captured: Option<(u32, u32, Vec<u8>)>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    width: u32,
    height: u32,
    /// The world's drawing size as a share of the window's (1: all of
    /// it): the world and its post passes draw that much smaller and are
    /// stretched to the window ([`set_render_scale`](Self::set_render_scale)).
    scale: f32,
    /// The size the player asked the world to be drawn at, where the window
    /// may be larger ([`set_world_size`](Self::set_world_size)).
    asked_world: Option<(u32, u32)>,
    /// Which shadow cascades are drawn again each frame ([`ShadowSchedule`]):
    /// all four, as the game, unless a phone's lighter schedule is set.
    shadow_schedule: ShadowSchedule,
    depth: DepthTargets,
    scene_layout: wgpu::BindGroupLayout,

    draw_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    /// What the frame group binds besides its uniforms, to make it anew
    /// with another reflection cube.
    frame_binds: FrameBinds,
    shadow_pipeline_layout: wgpu::PipelineLayout,
    /// Per cascade: its layer of the shadow map, and its frame uniforms
    /// (the cascade's matrix as `view_proj`).
    shadow_layers: Vec<(wgpu::TextureView, wgpu::Buffer, wgpu::BindGroup)>,
    draw_buffer: wgpu::Buffer,
    palette_buffer: wgpu::Buffer,
    slot_buffer: wgpu::Buffer,
    draw_group: wgpu::BindGroup,
    /// By [`sampler_index`].
    samplers: [wgpu::Sampler; SAMPLERS],
    /// The renderer's sampling before the 360's, to compare against
    /// ([`set_earlier_sampling`](Self::set_earlier_sampling)).
    earlier_samplers: [wgpu::Sampler; SAMPLERS],
    earlier_sampling: bool,
    /// Every material's record ([`Materials`]).
    material_records: Materials,
    /// Whether group 4 holds every record at once ([`material_table`]), or
    /// the draw's alone at an offset set as the material changes.
    material_table: bool,
    /// Group 2: the texture array and samplers ([`TextureSlots`]).
    texture_slots: TextureSlots<wgpu::TextureView>,
    maps_layout: wgpu::BindGroupLayout,
    maps_group: wgpu::BindGroup,

    shaders: HashMap<VertexLayout, wgpu::ShaderModule>,
    layouts: Layouts,
    pipelines: FastMap<PipelineKey, wgpu::RenderPipeline>,
    /// The glow layer's pipelines for additive and translucent keys.
    glow_pipelines: FastMap<PipelineKey, wgpu::RenderPipeline>,
    /// Opaque keys' depth pre-pass pipelines and their shading at the
    /// depth it left ([`WgpuBackend::encode_world`]).
    depth_pipelines: FastMap<PipelineKey, wgpu::RenderPipeline>,
    equal_pipelines: FastMap<PipelineKey, wgpu::RenderPipeline>,
    /// Fading keys' depth alone, laid before their colour is blended over
    /// it ([`WgpuBackend::lay_model`]).
    fading_depth_pipelines: FastMap<PipelineKey, wgpu::RenderPipeline>,
    /// The model draws are recorded as ([`RenderBackend::next_model`]).
    model: u32,
    /// Whether opaque surfaces' depth is laid first, so each pixel is shaded
    /// once ([`Prepass`]).
    prepass: Prepass,
    /// Whether draws out of view are left out of all but the shadow
    /// passes ([`set_view_cull`](Self::set_view_cull)).
    view_cull: bool,
    /// What the frames drew: since last taken, and in the last one.
    work: std::cell::Cell<(work::DrawWork, work::DrawWork)>,
    waits: work::Waits,
    shadow_pipelines: FastMap<ShadowKey, wgpu::RenderPipeline>,
    /// The pipelines made on first use and the time that took
    /// ([`take_pipeline_work`](Self::take_pipeline_work)).
    pipeline_work: crate::PipelineWork,
    /// The driver's pipeline cache, where the device keeps one (Vulkan):
    /// every pipeline built goes through it, and its data is saved for
    /// the next run ([`use_pipeline_cache`](Self::use_pipeline_cache)).
    pipeline_cache: Option<wgpu::PipelineCache>,
    /// When the backend started, for animated surfaces.
    started: std::time::Instant,
    /// Bloom, exposure and grade after the world.
    post: post::Post,
    /// The dark patches under people and vehicles.
    blobs: blob::Blobs,
    /// See [`WgpuBackend::set_repeated_frame`].
    repeated_frame: bool,
    sky: wgpu::RenderPipeline,
    /// The clouds' mass map ([`crate::clouds`]): what draws it, its numbers,
    /// itself, and the sky's group that reads it.
    cloud_map_pipeline: wgpu::RenderPipeline,
    cloud_map_layout: wgpu::BindGroupLayout,
    cloud_map_params: wgpu::Buffer,
    cloud_map: wgpu::TextureView,
    cloud_group: wgpu::BindGroup,
    /// The cascades the shadow map holds, as last drawn.
    cascades: std::cell::Cell<Option<shadow::Cascades>>,
    vertex_buffers: Slots<VertexBuffer>,
    /// Pages of vertices by stride, of indices by format ([`Pool`]).
    vertex_pools: FastMap<u32, Pool>,
    index_pools: FastMap<IndexFormat, Pool>,
    /// The next page's number.
    next_page: u32,
    index_buffers: Slots<IndexBuffer>,
    textures: Slots<Texture>,
    materials: FastMap<MaterialId, Material>,

    frame: Option<OpenFrame>,
    /// The last frame's lists, emptied, for the next ([`Spare`]).
    spare: Option<Spare>,
    /// Frames ended so far, which is also the number of the open frame.
    frames: u64,
    /// The GPU time of each frame's stages, where the device can tell.
    timer: Option<timer::GpuTimer>,
    /// The last two offscreen frames' submissions, newest last
    /// ([`wait_for_frame_before_last`](Self::wait_for_frame_before_last)).
    submitted: [Option<wgpu::SubmissionIndex>; 2],
}

fn device_error(e: impl std::fmt::Display) -> BackendError {
    BackendError::Device(e.to_string())
}

fn wgpu_vertex_format(f: VertexFormat) -> wgpu::VertexFormat {
    match f {
        VertexFormat::Float1 => wgpu::VertexFormat::Float32,
        VertexFormat::Float2 => wgpu::VertexFormat::Float32x2,
        VertexFormat::Float3 => wgpu::VertexFormat::Float32x3,
        VertexFormat::Float4 => wgpu::VertexFormat::Float32x4,
        VertexFormat::UNorm4x8 | VertexFormat::Bgra8 => wgpu::VertexFormat::Unorm8x4,
        VertexFormat::UInt4x8 => wgpu::VertexFormat::Uint8x4,
        VertexFormat::Half2 => wgpu::VertexFormat::Float16x2,
        VertexFormat::Half4 => wgpu::VertexFormat::Float16x4,
    }
}

/// `layout`'s elements as shader locations 0, 1, ...
fn vertex_attributes(layout: &VertexLayout) -> Vec<wgpu::VertexAttribute> {
    layout
        .elements()
        .iter()
        .enumerate()
        .map(|(i, e)| wgpu::VertexAttribute {
            format: wgpu_vertex_format(e.format),
            offset: u64::from(e.offset),
            shader_location: i as u32,
        })
        .collect()
}

fn wgpu_index_format(f: IndexFormat) -> wgpu::IndexFormat {
    match f {
        IndexFormat::U16 => wgpu::IndexFormat::Uint16,
        IndexFormat::U32 => wgpu::IndexFormat::Uint32,
    }
}

fn wgpu_topology(t: Topology) -> Result<wgpu::PrimitiveTopology, BackendError> {
    Ok(match t {
        Topology::PointList => wgpu::PrimitiveTopology::PointList,
        Topology::LineList => wgpu::PrimitiveTopology::LineList,
        Topology::LineStrip => wgpu::PrimitiveTopology::LineStrip,
        Topology::TriangleList => wgpu::PrimitiveTopology::TriangleList,
        Topology::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
        Topology::TriangleFan => return Err(BackendError::Unsupported("triangle fans")),
    })
}

/// `data` padded with zeros to a multiple of 4 bytes, wgpu's copy alignment.
fn padded(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if data.len().is_multiple_of(4) {
        data.into()
    } else {
        let mut v = data.to_vec();
        v.resize(data.len().next_multiple_of(4), 0);
        v.into()
    }
}

fn check_range(first: u32, count: u32, available: u32) -> Result<(), BackendError> {
    let end = u64::from(first) + u64::from(count);
    if end > u64::from(available) {
        return Err(BackendError::DrawOutOfBounds {
            first: first.into(),
            end,
            available: available.into(),
        });
    }
    Ok(())
}

fn uniform_entry(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

impl WgpuBackend {
    /// A backend presenting to `window` (a winit window in an `Arc`, or
    /// anything else wgpu accepts as a surface target).
    pub fn for_window<W>(
        window: W,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<Self, BackendError>
    where
        W: wgpu::WindowHandle
            + wgpu::rwh::HasDisplayHandle
            + std::fmt::Debug
            + Send
            + Sync
            + Clone
            + 'static,
    {
        let system = window_system(&window);
        let instance = wgpu::Instance::new(instance_descriptor(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone())),
        ));
        let surface = instance.create_surface(window).map_err(device_error)?;
        let (adapter, device, queue) = pollster::block_on(open(&instance, Some(&surface), system))?;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or_else(|| BackendError::Device("surface not supported by the adapter".into()))?;
        let caps = surface.get_capabilities(&adapter);
        // Copying a frame out (photo mode's pictures), where the surface
        // allows it.
        if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        if let Some(srgb) = caps.formats.iter().copied().find(|f| f.is_srgb()) {
            config.format = srgb;
        }
        // The overlay draws through the frame's gamma (non-sRGB) view, where
        // the adapter lets a surface have one ([`OverlayTarget`]).
        if adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS)
        {
            config.view_formats = vec![config.format.remove_srgb_suffix()];
        }
        config.present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        surface.configure(&device, &config);
        Ok(Self::new(
            adapter,
            device,
            queue,
            Target::Window {
                surface: Some(surface),
                config,
                instance,
            },
            width.max(1),
            height.max(1),
        ))
    }

    /// A backend rendering into an offscreen image, read back with
    /// [`read_pixels`](Self::read_pixels). Fails when no GPU (or software
    /// rasteriser) is available.
    pub fn headless(width: u32, height: u32) -> Result<Self, BackendError> {
        let instance = wgpu::Instance::new(instance_descriptor(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        ));
        let (adapter, device, queue) =
            pollster::block_on(open(&instance, None, pick::WindowSystem::Other))?;
        keep_driver_loaded(&instance, &adapter);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[format.remove_srgb_suffix()],
        });
        Ok(Self::new(
            adapter,
            device,
            queue,
            Target::Offscreen { texture, format },
            width,
            height,
        ))
    }

    fn new(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: Target,
        width: u32,
        height: u32,
    ) -> Self {
        let timer = timer::GpuTimer::new(&device, &queue);
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                uniform_entry(0, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // The shadow passes draw into the map, so their frame group can't
        // also bind it.
        let shadow_frame_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("shadow frame"),
                entries: &[uniform_entry(0, false)],
            });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draw"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let material_table = material_table(device.features());
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            // Every material's record (see `Materials`).
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(material_binding_size(
                        material_table,
                    )),
                },
                count: None,
            }],
        });
        // Every material's textures, and the samplers (see `TextureSlots`).
        let maps_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material maps"),
            entries: &maps_layout_entries(texture_capacity(
                device.limits().max_binding_array_elements_per_shader_stage,
            )),
        });
        // Depth beneath and colour to mirror, for water: copies of the
        // depth buffer and the world's target made before the first water
        // draw.
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("standard"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&draw_layout),
                Some(&maps_layout),
                Some(&scene_layout),
                Some(&material_layout),
            ],
            immediate_size: 0,
        });
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow"),
                bind_group_layouts: &[
                    Some(&shadow_frame_layout),
                    Some(&draw_layout),
                    Some(&maps_layout),
                    None,
                    Some(&material_layout),
                ],
                immediate_size: 0,
            });
        // The clouds' mass map and its sampler, at bindings that don't clash
        // with the draw group's in the shared source.
        let cloud_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[Some(&frame_layout), Some(&cloud_layout)],
            immediate_size: 0,
        });
        let cloud_map_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cloud map"),
            source: wgpu::ShaderSource::Wgsl(shader::cloud_map_source().into()),
        });
        // Its layout is read from its shader.
        let cloud_map_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cloud map"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &cloud_map_module,
                entry_point: Some("vs_cloud_map"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &cloud_map_module,
                entry_point: Some("fs_cloud_map"),
                compilation_options: Default::default(),
                targets: &[Some(CLOUD_MAP_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let cloud_map_layout = cloud_map_pipeline.get_bind_group_layout(0);
        let cloud_map_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud map"),
            size: size_of::<crate::clouds::MapParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cloud_map = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cloud map"),
                size: wgpu::Extent3d {
                    width: crate::clouds::MAP_SIZE,
                    height: crate::clouds::MAP_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CLOUD_MAP_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let sky_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky"),
            source: wgpu::ShaderSource::Wgsl(shader::sky_source().into()),
        });
        // Drawn first, behind everything: no depth test or write.
        let sky = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky"),
            layout: Some(&sky_layout),
            vertex: wgpu::VertexState {
                module: &sky_module,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &sky_module,
                entry_point: Some("fs_sky"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: post::HDR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let frame_uniforms = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size_of::<FrameUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let shadow_map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d {
                width: shadow::SIZE,
                height: shadow::SIZE,
                depth_or_array_layers: shadow::CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: shadow::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_layers = (0..shadow::CASCADES as u32)
            .map(|i| {
                let buffer = frame_uniforms("shadow frame uniforms");
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow frame"),
                    layout: &shadow_frame_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                });
                let view = shadow_map.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                (view, buffer, group)
            })
            .collect();
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let frame_buffer = frame_uniforms("frame uniforms");
        let frame_binds = FrameBinds {
            layout: frame_layout,
            shadow_map: shadow_map.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            shadow_sampler,
            cube_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("reflection"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
        };
        // One texel a face: the shader takes a cube with a single mip for
        // none set.
        let no_cube = cube_texture(&device, 1, 1);
        let frame_group = frame_binds.group(&device, &frame_buffer, &no_cube);
        let draw_buffer = Self::draw_uniforms(&device, 1024);
        let palette_buffer = Self::palette(&device, INITIAL_PALETTE);
        let slot_buffer = Self::slots(&device, 1024);
        let draw_group = Self::draw_group(
            &device,
            &draw_layout,
            &draw_buffer,
            &palette_buffer,
            &slot_buffer,
        );
        // `M2_WRAP=mirror` flips every second repeat (to see whether model
        // texture seams, not the data, make the cliff bands).
        let repeat = if std::env::var("M2_WRAP").is_ok_and(|v| v == "mirror") {
            wgpu::AddressMode::MirrorRepeat
        } else {
            wgpu::AddressMode::Repeat
        };
        let samplers: [wgpu::Sampler; SAMPLERS] = std::array::from_fn(|i| {
            let (filter, clamp_v, clamp_u) = (i / 4, i & 2 != 0, i & 1 != 0);
            let mode = |clamp| {
                if clamp {
                    wgpu::AddressMode::ClampToEdge
                } else {
                    repeat
                }
            };
            let (texel, mip) = match filter {
                SAMPLE_POINT => (wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest),
                SAMPLE_NEAREST_MIP => (wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest),
                _ => (wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear),
            };
            let base_only = matches!(filter, SAMPLE_POINT | SAMPLE_BASE_MAP);
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("base"),
                address_mode_u: mode(clamp_u),
                address_mode_v: mode(clamp_v),
                address_mode_w: wgpu::AddressMode::Repeat,
                mag_filter: texel,
                min_filter: texel,
                mipmap_filter: mip,
                // The base map only, where the 360 asks for it.
                lod_max_clamp: if base_only { 0.0 } else { 32.0 },
                // The 360 filters with no anisotropy (0x82203958 asks for
                // it only on header flag 0x80, which no texture sets).
                anisotropy_clamp: 1,
                ..Default::default()
            })
        });
        // The renderer's sampling before the 360's (`set_earlier_sampling`):
        // linear, 8x anisotropic, clamped only on a material's own `clamp`
        // (its records then name 0 or 3).
        let cloud_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds"),
            layout: &cloud_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&cloud_map),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&samplers[0]),
                },
            ],
        });
        let earlier_samplers: [wgpu::Sampler; SAMPLERS] = std::array::from_fn(|i| {
            let mode = if i & 3 == 3 {
                wgpu::AddressMode::ClampToEdge
            } else {
                repeat
            };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("base (earlier)"),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            })
        });
        let white = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("white"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255; 4],
            )
            .create_view(&Default::default());
        let depth = Self::depth_targets(&device, &scene_layout, width, height);
        let output = match &target {
            Target::Window { config, .. } => config.format,
            Target::Offscreen { format, .. } => *format,
        };
        let blobs = blob::Blobs::new(&device);
        let post = post::Post::new(&device, output, width, height, &depth.view);
        let indirect = batch::Indirect::supported(&adapter.get_info(), device.features())
            .then(|| batch::Indirect::new(&device, 4096));
        Self {
            indirect,
            material_records: Self::materials(&device, &material_layout, 1, material_table),
            material_table,
            texture_slots: TextureSlots::new(
                white.clone(),
                texture_capacity(device.limits().max_binding_array_elements_per_shader_stage),
            ),
            maps_group: Self::maps_group(&device, &maps_layout, &[&white], &samplers),
            maps_layout,
            adapter,
            device,
            submitter: submit::Submitter::new(queue.clone()),
            queue,
            target,
            width,
            height,
            scale: 1.0,
            asked_world: None,
            shadow_schedule: ShadowSchedule::Every,
            depth,
            scene_layout,
            draw_layout,
            material_layout,
            pipeline_layout,
            frame_buffer,
            frame_group,
            frame_binds,
            shadow_pipeline_layout,
            shadow_layers,
            draw_buffer,
            palette_buffer,
            slot_buffer,
            draw_group,
            samplers,
            earlier_samplers,
            earlier_sampling: false,
            shaders: HashMap::new(),
            layouts: Layouts::default(),
            pipelines: FastMap::default(),
            glow_pipelines: FastMap::default(),
            depth_pipelines: FastMap::default(),
            equal_pipelines: FastMap::default(),
            fading_depth_pipelines: FastMap::default(),
            model: 0,
            prepass: Prepass::new(),
            view_cull: std::env::var("M2_VIEW_CULL").map_or(true, |v| v != "off"),
            work: std::cell::Cell::default(),
            waits: work::Waits::default(),
            shadow_pipelines: FastMap::default(),
            pipeline_work: crate::PipelineWork::default(),
            pipeline_cache: None,
            cascades: std::cell::Cell::new(None),
            started: std::time::Instant::now(),
            blobs,
            post,
            repeated_frame: false,
            sky,
            cloud_map_pipeline,
            cloud_map_layout,
            cloud_map_params,
            cloud_map,
            cloud_group,
            vertex_buffers: Slots::default(),
            vertex_pools: FastMap::default(),
            index_pools: FastMap::default(),
            next_page: 0,
            index_buffers: Slots::default(),
            textures: Slots::default(),
            materials: FastMap::default(),
            frame: None,
            spare: None,
            capture_wanted: false,
            captured: None,
            frames: 0,
            timer,
            submitted: [None, None],
        }
    }

    fn draw_uniforms(device: &wgpu::Device, draws: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draw uniforms"),
            size: draws * DRAW_UNIFORM_SIZE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn slots(device: &wgpu::Device, slots: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draw slots"),
            size: slots * SLOT_SIZE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn palette(device: &wgpu::Device, matrices: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bone palette"),
            size: matrices * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn draw_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        palette: &wgpu::Buffer,
        slots: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draw"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: palette.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: slots.as_entire_binding(),
                },
            ],
        })
    }

    /// The depth buffer, and the copy of it water reads (what lies
    /// beneath), with the copy's bind group.
    fn depth_targets(
        device: &wgpu::Device,
        scene_layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
    ) -> DepthTargets {
        let texture = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage,
                view_formats: &[],
            })
        };
        let depth = texture(
            "depth",
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        // Copied back for the glows when something fades (`encode_glows`).
        let scene = texture(
            "scene depth",
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene colour"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: post::HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: scene_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &scene.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &color.create_view(&Default::default()),
                    ),
                },
            ],
        });
        DepthTargets {
            view: depth.create_view(&Default::default()),
            depth,
            scene,
            color,
            group,
        }
    }

    /// `samplers` are the repeating and clamping ones.
    /// `desc`'s record, its maps at places `textures` (see [`Material`]).
    fn material_uniforms(desc: &MaterialDesc, textures: [u32; 8]) -> MaterialUniforms {
        let cutoff = match desc.blend {
            BlendMode::Masked { cutoff } => cutoff,
            _ => 0.0,
        };
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        MaterialUniforms {
            color: desc.color,
            params: [
                cutoff,
                flag(desc.lit),
                flag(desc.vertex_color),
                flag(desc.fog),
            ],
            detail: [
                match desc.detail {
                    Some(d) if d.tile > 0.0 => 1.0 / d.tile,
                    _ => 0.0,
                },
                DETAIL_FADE,
                flag(desc.soft_edge),
                desc.layers.iter().take_while(|l| l.is_some()).count() as f32,
            ],
            specular: match desc.specular {
                Some(s) => [s.color[0], s.color[1], s.color[2], s.power],
                None => [0.0; 4],
            },
            maps: [
                flag(desc.specular.is_some_and(|s| s.map.is_some())),
                flag(desc.normal_map.is_some()),
                flag(desc.normal_map.is_some_and(|n| n.alpha_x)),
                flag(desc.ground),
            ],
            direct: [
                desc.direct[0],
                desc.direct[1],
                desc.direct[2],
                flag(desc.beam),
            ],
            ambient: [
                desc.ambient[0],
                desc.ambient[1],
                desc.ambient[2],
                ground_fit()[4],
            ],
            ground: match (desc.ground, desc.ground_fade, desc.depth_fade) {
                (true, Some(f), _) => [
                    f.global_start,
                    1.0 / (f.global_end - f.global_start).max(1e-3),
                    f.detail_start,
                    1.0 / (f.detail_end - f.detail_start).max(1e-3),
                ],
                (true, None, _) => {
                    let fit = ground_fit();
                    [fit[0], 1.0 / fit[1], fit[2], 1.0 / fit[3]]
                }
                (false, _, Some(f)) => [f.gone, 1.0 / (f.gone - f.whole).max(1e-3), 0.0, 0.0],
                (false, _, None) => [0.0; 4],
            },
            layer_uv: {
                let mut rows = [[0.0; 4]; 8];
                for (i, l) in desc.layers.iter().enumerate() {
                    if let Some(l) = l {
                        rows[i * 2] = l.uv[0];
                        rows[i * 2 + 1] = l.uv[1];
                    }
                }
                rows
            },
            emissive: match desc.emissive {
                Some(e) => [e.color[0], e.color[1], e.color[2], flag(e.map.is_some())],
                None => [0.0; 4],
            },
            reflection: match desc.reflection {
                Some(r) => [
                    r.strength,
                    r.fresnel.unwrap_or(-1.0),
                    flag(desc.rim),
                    desc.refraction,
                ],
                None => [0.0, -1.0, flag(desc.rim), desc.refraction],
            },
            water: [
                flag(desc.water),
                desc.water_sky,
                desc.water_waves,
                desc.water_fade,
            ],
            tex: [textures[0], textures[1], textures[2], textures[3]],
            layer_tex: [textures[4], textures[5], textures[6], textures[7]],
            samp: [
                sampler_index(desc),
                desc.lod_bias.to_bits(),
                u32::from(desc.clamp),
                0,
            ],
        }
    }

    /// The material buffer with room for `records` records, the default
    /// material's first.
    fn materials(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        records: usize,
        table: bool,
    ) -> Materials {
        let size = std::mem::size_of::<MaterialUniforms>() as u64;
        let records = if table {
            records.next_multiple_of(MATERIAL_WINDOW as usize)
        } else {
            records
        };
        let stride = if table {
            size
        } else {
            size.next_multiple_of(u64::from(
                device.limits().min_uniform_buffer_offset_alignment.max(1),
            ))
        };
        let records = records.max(1);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("materials"),
            size: stride * records as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = Self::material_records_group(device, layout, &buffer, table);
        let default = Self::material_uniforms(&MaterialDesc::default(), [0; 8]);
        Materials {
            records: vec![default],
            free: Vec::new(),
            stride,
            buffer,
            group,
        }
    }

    fn material_records_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
        table: bool,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: std::num::NonZeroU64::new(material_binding_size(table)),
                }),
            }],
        })
    }

    /// Group 2: `views` by place, and the samplers (see [`sampler_index`]).
    fn maps_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        views: &[&wgpu::TextureView],
        samplers: &[wgpu::Sampler; SAMPLERS],
    ) -> wgpu::BindGroup {
        let samplers: Vec<&wgpu::Sampler> = samplers.iter().collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material maps"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(views),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::SamplerArray(&samplers),
                },
            ],
        })
    }

    /// Writes material place `slot`'s record, growing the buffer if it
    /// has no room.
    fn write_material(&mut self, slot: u32, record: MaterialUniforms) {
        let earlier = self.earlier_sampling;
        let m = &mut self.material_records;
        let slot = slot as usize;
        if slot >= m.records.len() {
            m.records.resize(slot + 1, record);
        }
        m.records[slot] = record;
        if (slot as u64 + 1) * m.stride > m.buffer.size() {
            let records = (slot + 1).next_power_of_two();
            let grown = Self::materials(
                &self.device,
                &self.material_layout,
                records,
                self.material_table,
            );
            m.buffer = grown.buffer;
            m.group = grown.group;
            let mut bytes = vec![0u8; m.records.len() * m.stride as usize];
            for (i, r) in m.records.iter().enumerate() {
                let at = i * m.stride as usize;
                bytes[at..at + std::mem::size_of::<MaterialUniforms>()]
                    .copy_from_slice(bytemuck::bytes_of(&sampled(*r, earlier)));
            }
            self.submitter.write_buffer(&m.buffer, 0, &bytes);
        } else {
            self.submitter.write_buffer(
                &m.buffer,
                slot as u64 * m.stride,
                bytemuck::bytes_of(&sampled(record, earlier)),
            );
        }
    }

    /// Binds group 4 as a pass begins.
    fn bind_materials(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(4, &self.material_records.group, &[0]);
    }

    /// Binds `id`'s record (or, with the table, the window holding it) for
    /// the draws after, if it isn't bound already.
    fn bind_material(&self, pass: &mut wgpu::RenderPass<'_>, id: MaterialId, run: &mut batch::Run) {
        let slot = u64::from(self.material_slot(id));
        let first = if self.material_table {
            slot - slot % u64::from(MATERIAL_WINDOW)
        } else {
            slot
        };
        let offset = first * self.material_records.stride;
        if run.material != Some(offset) {
            self.flush(pass, run);
            pass.set_bind_group(4, &self.material_records.group, &[offset as u32]);
            run.material = Some(offset);
        }
    }

    /// Frees a removed material's place and its holds on its maps.
    fn let_go(&mut self, old: &Material) {
        for &t in &old.textures {
            self.texture_slots.release(t);
        }
        self.material_records.free.push(old.slot);
    }

    /// The place of `id`'s record (the default material's for one not set).
    fn material_slot(&self, id: MaterialId) -> u32 {
        self.materials.get(&id).map_or(0, |m| m.slot)
    }

    /// The GPU and graphics API in use.
    pub fn adapter_summary(&self) -> AdapterSummary {
        let info = self.adapter.get_info();
        AdapterSummary {
            name: info.name,
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
        }
    }

    /// Whether nothing is drawn, on wgpu's backend that does no work.
    pub fn is_noop(&self) -> bool {
        self.adapter.get_info().backend == wgpu::Backend::Noop
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Size of the frames being rendered.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Completed frames.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Follows a window resize. Zero sizes (a minimised window) are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == (self.width, self.height) {
            return;
        }
        self.land();
        self.width = width;
        self.height = height;
        self.size_world();
        if let Target::Window {
            surface, config, ..
        } = &mut self.target
        {
            config.width = width;
            config.height = height;
            if let Some(surface) = surface {
                surface.configure(&self.device, config);
            }
        }
    }

    /// Lets the window's surface go, as Android takes it when the app goes
    /// to the background: every texture, buffer and pipeline stays, and
    /// frames are skipped until [`resume`](Self::resume).
    pub fn suspend(&mut self) {
        self.land();
        if let Target::Window { surface, .. } = &mut self.target {
            *surface = None;
        }
    }

    /// Makes the window's surface again for `window` (the same window, its
    /// new native surface) at `width` x `height`, coming back from the
    /// background.
    pub fn resume<W>(&mut self, window: W, width: u32, height: u32) -> Result<(), BackendError>
    where
        W: wgpu::WindowHandle + wgpu::rwh::HasDisplayHandle + Send + Sync + 'static,
    {
        let Target::Window {
            surface,
            config,
            instance,
        } = &mut self.target
        else {
            return Ok(());
        };
        self.submitter.wait();
        let made = instance.create_surface(window).map_err(device_error)?;
        config.width = width.max(1);
        config.height = height.max(1);
        made.configure(&self.device, config);
        *surface = Some(made);
        let (w, h) = (config.width, config.height);
        if (w, h) != (self.width, self.height) {
            self.width = w;
            self.height = h;
            self.size_world();
        }
        Ok(())
    }

    /// Draws the world at `scale` (0.25 to 1) of the window's size, as a
    /// phone needs: the world's passes and its post passes run on that
    /// many fewer pixels and the last pass stretches them to the window
    /// (it samples by position, filtered). The HUD stays sharp.
    pub fn set_render_scale(&mut self, scale: f32) {
        let scale = scale.clamp(0.25, 1.0);
        if scale != self.scale {
            self.scale = scale;
            self.size_world();
        }
    }

    /// Redraws the far shadow cascades less often (`light`), as a phone
    /// needs: under two shadow passes a frame for the game's four
    /// ([`shadow::refreshes_lightly`]).
    pub fn set_light_shadows(&mut self, light: bool) {
        self.shadow_schedule = if light {
            ShadowSchedule::Light
        } else {
            ShadowSchedule::Every
        };
    }

    /// Which shadow cascades are drawn again each frame.
    pub fn set_shadow_schedule(&mut self, schedule: ShadowSchedule) {
        self.shadow_schedule = schedule;
    }

    /// Samples textures as the renderer did before the 360's sampler
    /// state (8x anisotropic, no LOD bias, clamped only on a material's own
    /// `clamp`) or as the 360 does (the default), to compare the two.
    pub fn set_earlier_sampling(&mut self, on: bool) {
        if on == self.earlier_sampling {
            return;
        }
        self.earlier_sampling = on;
        self.texture_slots.changed = true;
        let m = &self.material_records;
        let mut bytes = vec![0u8; m.records.len() * m.stride as usize];
        for (i, r) in m.records.iter().enumerate() {
            let at = i * m.stride as usize;
            bytes[at..at + std::mem::size_of::<MaterialUniforms>()]
                .copy_from_slice(bytemuck::bytes_of(&sampled(*r, on)));
        }
        self.submitter.write_buffer(&m.buffer, 0, &bytes);
    }

    /// Whether textures are sampled the earlier way.
    pub fn earlier_sampling(&self) -> bool {
        self.earlier_sampling
    }

    /// Runs the 360's anti-aliasing pass or not (on by default, as the
    /// game).
    pub fn set_antialias(&mut self, on: bool) {
        self.post.set_antialias(on);
    }

    /// The motion blur ([`Lighting::motion_blur`](crate::Lighting)) run or
    /// not; on until told otherwise.
    pub fn set_motion_blur(&mut self, on: bool) {
        self.post.set_motion_blur(on);
    }

    /// The frames from here on draw the step the last one drew (`true`), or
    /// a new one: the motion blur then moves as it did on that frame
    /// ([`DrawQueue::with_places`](crate::DrawQueue::with_places) for what
    /// is drawn).
    pub fn set_repeated_frame(&mut self, repeated: bool) {
        self.repeated_frame = repeated;
    }

    /// Whether the anti-aliasing pass runs.
    pub fn antialias(&self) -> bool {
        self.post.antialias()
    }

    /// Leaves draws wholly out of view out of the depth, world, water and
    /// glow passes (the default), as the game draws what its view sees
    /// (docs/fidelity/lod.md); they still cast into view. Off, or with
    /// `M2_VIEW_CULL=off`, every draw goes through every pass, to compare.
    pub fn set_view_cull(&mut self, on: bool) {
        self.view_cull = on;
    }

    /// The shadow cascades' schedule now.
    pub fn shadow_schedule(&self) -> ShadowSchedule {
        self.shadow_schedule
    }

    /// Draws the world at `size` pixels, stretched to the window by the last
    /// pass (as [`set_render_scale`](Self::set_render_scale), which still
    /// takes its share of it); `None`, or a size that doesn't fit the
    /// window: the window's own. The HUD stays at the window's size.
    pub fn set_world_size(&mut self, size: Option<(u32, u32)>) {
        if size == self.asked_world {
            return;
        }
        self.asked_world = size;
        let window = (self.width, self.height);
        if crate::world_size(window, size, self.scale) != self.world_size() {
            self.land();
            self.size_world();
        }
    }

    /// The size of the images the world is drawn into now.
    pub fn world_size(&self) -> (u32, u32) {
        self.post.size()
    }

    /// Remakes the world's targets at the size [`crate::world_size`] says.
    fn size_world(&mut self) {
        let (w, h) = crate::world_size((self.width, self.height), self.asked_world, self.scale);
        self.depth = Self::depth_targets(&self.device, &self.scene_layout, w, h);
        self.post.resize(&self.device, w, h, &self.depth.view);
    }

    /// Switches vertical sync (window targets only).
    pub fn set_vsync(&mut self, vsync: bool) {
        self.land();
        if let Target::Window {
            surface, config, ..
        } = &mut self.target
        {
            config.present_mode = if vsync {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            };
            if let Some(surface) = surface {
                surface.configure(&self.device, config);
            }
        }
    }

    /// The last frame of a headless backend as tightly packed RGBA8 rows.
    pub fn read_pixels(&self) -> Result<Vec<u8>, BackendError> {
        let Target::Offscreen { texture, .. } = &self.target else {
            return Err(BackendError::Unsupported("reading back a window"));
        };
        self.submitter.wait();
        read_texture(&self.device, &self.queue, texture, self.width, self.height)
    }

    /// Asks for a copy of the next window frame as it is presented (offscreen,
    /// [`read_pixels`](Self::read_pixels) reads any frame). False where the
    /// window's surface can't be copied from.
    pub fn request_capture(&mut self) -> bool {
        let ok = match &self.target {
            Target::Window { config, .. } => config.usage.contains(wgpu::TextureUsages::COPY_SRC),
            Target::Offscreen { .. } => true,
        };
        self.capture_wanted = ok;
        ok
    }

    /// The frame copied after [`request_capture`](Self::request_capture):
    /// width, height and RGBA bytes, rows top down.
    pub fn take_capture(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        if self.capture_wanted
            && let Target::Offscreen { .. } = self.target
            && let Ok(px) = self.read_pixels()
        {
            self.capture_wanted = false;
            return Some((self.width, self.height, px));
        }
        self.captured.take()
    }

    /// The format an overlay draws in: the frame's without sRGB where the
    /// frame may be viewed so (always offscreen; a window's surface where
    /// it was configured with that view format), else the frame's.
    fn overlay_format(&self) -> wgpu::TextureFormat {
        let format = self.color_format();
        match &self.target {
            Target::Window { config, .. }
                if !config.view_formats.contains(&format.remove_srgb_suffix()) =>
            {
                format
            }
            _ => format.remove_srgb_suffix(),
        }
    }

    fn color_format(&self) -> wgpu::TextureFormat {
        match &self.target {
            Target::Window { config, .. } => config.format,
            Target::Offscreen { format, .. } => *format,
        }
    }

    fn pipeline_key(&self, call: &DrawCall) -> Result<PipelineKey, BackendError> {
        let vb = self.vertex_buffers.get(call.vertex_buffer.0)?;
        let desc = self
            .materials
            .get(&call.material)
            .map(|m| m.desc)
            .unwrap_or_default();
        if let Some(t) = desc.texture {
            self.textures.get(t.0)?;
        }
        let strip = matches!(call.topology, Topology::TriangleStrip | Topology::LineStrip);
        let strip_index = match call.geometry {
            Geometry::Indexed { buffer, .. } if strip => {
                Some(self.index_buffers.get(buffer.0)?.desc.format)
            }
            _ => None,
        };
        wgpu_topology(call.topology)?;
        let faded = call.tint[3] < 1.0 && !call.surface.display_blend;
        let blend = match crate::PipelineBlend::from(desc.blend).into() {
            BlendKind::Opaque | BlendKind::Masked if faded => BlendKind::Fading,
            blend => blend,
        };
        Ok(PipelineKey {
            layout: vb.layout,
            topology: call.topology,
            strip_index,
            blend,
            double_sided: desc.double_sided,
            depth_bias: desc.depth_bias,
        })
    }

    fn ensure_pipeline(&mut self, key: &PipelineKey) -> Result<(), BackendError> {
        if self.pipelines.contains_key(key) {
            return Ok(());
        }
        let started = std::time::Instant::now();
        // The world draws in floating point; the post pass brings it to
        // the frame.
        let color_format = post::HDR_FORMAT;
        let layout = self.layouts.get(key.layout).clone();
        let attributes = vertex_attributes(&layout);
        let module = self.shader_module(&layout).clone();
        let module = &module;
        let device = &self.device;
        let translucent = matches!(
            key.blend,
            BlendKind::Translucent | BlendKind::Additive | BlendKind::Fading
        );
        let blend = match key.blend {
            // The frame's alpha says where the motion blur runs
            // (`fs_solid`): as the fading solid has it itself (`fs_fade`).
            BlendKind::Fading => Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::Src,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::REPLACE,
            }),
            // As what lies behind it has it.
            BlendKind::Translucent => Some(wgpu::BlendState {
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                ..wgpu::BlendState::ALPHA_BLENDING
            }),
            BlendKind::Additive => Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            _ => None,
        };
        let topology = wgpu_topology(key.topology)?;
        let cache = self.pipeline_cache.as_ref();
        // A world pipeline shading with `entry` (none: depth alone, from
        // the shadow casters' vertex stage, which places vertices exactly
        // as `vs_main` does; `fs_shadow`: so too, with what a cut-out cuts
        // away, in a pass with colour), its depth written or not and tested
        // with `compare`.
        let make_with = |entry: Option<&str>,
                         blend: Option<wgpu::BlendState>,
                         write: bool,
                         compare: wgpu::CompareFunction| {
            let depth_only = matches!(entry, None | Some("fs_shadow"));
            let targets = [Some(wgpu::ColorTargetState {
                format: color_format,
                blend,
                write_mask: if depth_only {
                    wgpu::ColorWrites::empty()
                } else {
                    wgpu::ColorWrites::ALL
                },
            })];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry.unwrap_or("depth")),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(if depth_only { "vs_shadow" } else { "vs_main" }),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: u64::from(layout.stride()),
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    strip_index_format: key.strip_index.map(wgpu_index_format),
                    // The game's triangles wind clockwise seen from their front in
                    // its right-handed world: anticlockwise on screen.
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: (!key.double_sided).then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    // Depth is reversed, so a positive bias is towards the camera.
                    bias: if key.depth_bias {
                        wgpu::DepthBiasState {
                            constant: 8,
                            slope_scale: 1.0,
                            clamp: 0.0,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: Default::default(),
                fragment: entry.map(|entry| wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache,
            })
        };
        let make = |entry: &str, blend: Option<wgpu::BlendState>| {
            make_with(
                Some(entry),
                blend,
                !translucent,
                wgpu::CompareFunction::GreaterEqual,
            )
        };
        // Opaque surfaces' depth pre-pass and their shading after it, at
        // the depth it left (see `encode_world`).
        let prepass = (key.blend == BlendKind::Opaque).then(|| {
            (
                make_with(None, None, true, wgpu::CompareFunction::GreaterEqual),
                make_with(Some("fs_solid"), blend, false, wgpu::CompareFunction::Equal),
            )
        });
        // A fading draw's depth, laid before its colour (see `lay_model`).
        let fading_depth = (key.blend == BlendKind::Fading).then(|| {
            make_with(
                Some("fs_shadow"),
                None,
                true,
                wgpu::CompareFunction::GreaterEqual,
            )
        });
        // The glow layer's (see `encode_glows`): a glow adds itself, by its
        // alpha, in display values; a translucent surface hides what lies
        // behind it by its alpha, and a beam adds its light already scaled.
        let glow = match key.blend {
            BlendKind::Additive => Some(make("fs_glow", blend)),
            BlendKind::Translucent | BlendKind::Fading => Some(make(
                if key.blend == BlendKind::Fading {
                    "fs_fade_light"
                } else {
                    "fs_cover"
                },
                Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
            )),
            _ => None,
        };
        debug_assert_eq!(glow.is_some(), in_glow_layer(key.blend));
        let entry = match key.blend {
            BlendKind::Fading => "fs_fade",
            _ if translucent => "fs_main",
            _ => "fs_solid",
        };
        let pipeline = make(entry, blend);
        let made = 1 + u32::from(glow.is_some()) + u32::from(fading_depth.is_some());
        if let Some(glow) = glow {
            self.glow_pipelines.insert(*key, glow);
        }
        if let Some((depth, equal)) = prepass {
            self.depth_pipelines.insert(*key, depth);
            self.equal_pipelines.insert(*key, equal);
        }
        if let Some(depth) = fading_depth {
            self.fading_depth_pipelines.insert(*key, depth);
        }
        self.pipelines.insert(*key, pipeline);
        self.pipeline_work.record(made, started.elapsed());
        Ok(())
    }

    /// How `call`, drawn with pipeline `key`, casts sun shadows: opaque
    /// and cut-out lit triangles do.
    fn caster(
        &mut self,
        call: &DrawCall,
        key: &PipelineKey,
        instance_first: u32,
        instances: u32,
    ) -> Result<Option<Caster>, BackendError> {
        let (lit, cut_out) = self
            .materials
            .get(&call.material)
            .map_or((false, false), |m| {
                (m.desc.lit, matches!(m.desc.blend, BlendMode::Masked { .. }))
            });
        let triangles = matches!(
            key.topology,
            Topology::TriangleList | Topology::TriangleStrip | Topology::TriangleFan
        );
        // A fading one casts whole: the 360's shadow draws (0x821C4F30,
        // 0x821C50C0) read no opacity but the view's.
        let solid = matches!(
            key.blend,
            BlendKind::Opaque | BlendKind::Masked | BlendKind::Fading
        );
        if !lit || !triangles || !solid {
            return Ok(None);
        }
        let pipeline = ShadowKey {
            layout: key.layout,
            topology: key.topology,
            strip_index: key.strip_index,
            masked: cut_out,
        };
        self.ensure_shadow_pipeline(&pipeline)?;
        let local = self.vertex_buffers.get(call.vertex_buffer.0)?.bounds;
        let sphere = local.and_then(|(centre, radius)| {
            // Skinned vertices stray from their bind pose.
            let radius = if call.skin.is_some() {
                radius * 1.5 + 0.5
            } else {
                radius
            };
            if instances == 0 {
                return Some(shadow::transformed(call.world, (centre, radius)));
            }
            let palette = &self.frame.as_ref()?.palette;
            let (mut lo, mut hi, mut reach) =
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), 0.0f32);
            for m in palette.get(instance_first as usize..(instance_first + instances) as usize)? {
                let placed = crate::backend::instance_placement(Mat4::from_cols_array(m));
                let (c, r) = shadow::transformed(call.world * placed, (centre, radius));
                lo = lo.min(c);
                hi = hi.max(c);
                reach = reach.max(r);
            }
            Some(((lo + hi) * 0.5, (hi - lo).length() * 0.5 + reach))
        });
        Ok(Some(Caster { pipeline, sphere }))
    }

    fn shader_module(&mut self, layout: &VertexLayout) -> &wgpu::ShaderModule {
        let device = &self.device;
        let table = self.material_table;
        self.shaders.entry(layout.clone()).or_insert_with(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("standard"),
                source: wgpu::ShaderSource::Wgsl({
                    let source = shader::source(layout);
                    if table {
                        source.into()
                    } else {
                        shader::bound_material(&source).into()
                    }
                }),
            })
        })
    }

    fn ensure_shadow_pipeline(&mut self, key: &ShadowKey) -> Result<(), BackendError> {
        if self.shadow_pipelines.contains_key(key) {
            return Ok(());
        }
        let started = std::time::Instant::now();
        let topology = wgpu_topology(key.topology)?;
        let layout = self.layouts.get(key.layout).clone();
        let attributes = vertex_attributes(&layout);
        let module = self.shader_module(&layout).clone();
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow"),
                layout: Some(&self.shadow_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_shadow"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: u64::from(layout.stride()),
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    strip_index_format: key.strip_index.map(wgpu_index_format),
                    front_face: wgpu::FrontFace::Ccw,
                    // Both sides: walls seen edge-on from the sun and open
                    // meshes still cast.
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: shadow::FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                fragment: key.masked.then(|| wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_shadow"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            });
        self.shadow_pipelines.insert(*key, pipeline);
        self.pipeline_work.record(1, started.elapsed());
        Ok(())
    }

    /// Draws the casters among `draws` into each cascade's map.
    fn encode_shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &FrameUniforms,
        cascades: &shadow::Cascades,
        refresh: [bool; shadow::CASCADES],
        draws: &[RecordedDraw],
        work: &mut work::DrawWork,
    ) -> Result<(), BackendError> {
        for (i, (target, buffer, group)) in self.shadow_layers.iter().enumerate() {
            if !refresh[i] {
                continue;
            }
            let uniforms = FrameUniforms {
                view_proj: cascades.matrices[i].to_cols_array(),
                ..*frame
            };
            self.queue
                .write_buffer(buffer, 0, bytemuck::bytes_of(&uniforms));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, group, &[]);
            pass.set_bind_group(1, &self.draw_group, &[]);
            pass.set_bind_group(2, &self.maps_group, &[]);
            self.bind_materials(&mut pass);
            let mut pipeline_now: Option<&ShadowKey> = None;
            let mut run = batch::Run::default();
            for d in draws {
                let Some(caster) = &d.caster else {
                    continue;
                };
                if !cascades.casts_into(i, caster.sphere) {
                    continue;
                }
                work.passes[work::SHADOWS].count(d);
                if pipeline_now != Some(&caster.pipeline) {
                    self.flush(&mut pass, &mut run);
                    pass.set_pipeline(&self.shadow_pipelines[&caster.pipeline]);
                    pipeline_now = Some(&caster.pipeline);
                }
                // Opaque casters run no fragment stage.
                if caster.pipeline.masked {
                    self.bind_material(&mut pass, d.material, &mut run);
                }
                self.draw_geometry(&mut pass, d, &mut run)?;
            }
            self.flush(&mut pass, &mut run);
        }
        Ok(())
    }

    /// This frame's clouds into their mass map, from `noise`, as the game
    /// makes it anew each frame (0x821CEA28).
    fn encode_cloud_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        params: &crate::clouds::MapParams,
        noise: &wgpu::TextureView,
    ) {
        self.queue
            .write_buffer(&self.cloud_map_params, 0, bytemuck::bytes_of(params));
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud map"),
            layout: &self.cloud_map_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cloud_map_params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(noise),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.samplers[0]),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cloud map"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.cloud_map,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.cloud_map_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Water.
    fn is_water(&self, d: &RecordedDraw) -> bool {
        (self.materials.get(&d.material)).is_some_and(|m| m.desc.water)
    }

    /// Shows the scene behind it, bent (heat haze, shockwaves).
    fn refracts(&self, d: &RecordedDraw) -> bool {
        (self.materials.get(&d.material)).is_some_and(|m| m.desc.refraction > 0.0)
    }

    /// Shows the frame drawn so far through it.
    fn reads_the_frame(&self, d: &RecordedDraw) -> bool {
        self.is_water(d) || self.refracts(d)
    }

    /// The world's draws from the first that reads the frame or fades. What
    /// refracts after a fading one (a car's heat haze) shows what was drawn
    /// up to it, the fading ones too.
    fn encode_seen_through(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky: Vec3,
        draws: &[RecordedDraw],
        work: &mut work::DrawWork,
    ) -> Result<(), BackendError> {
        let mut rest = draws;
        loop {
            let again = rest
                .iter()
                .position(RecordedDraw::fades)
                .and_then(|f| Some(f + rest[f..].iter().position(|d| self.refracts(d))?));
            let (now, after) = rest.split_at(again.unwrap_or(rest.len()));
            self.encode_world(encoder, sky, now, false, work)?;
            if after.is_empty() {
                break;
            }
            encoder.copy_texture_to_texture(
                self.post.hdr_texture.as_image_copy(),
                self.depth.color.as_image_copy(),
                self.depth.color.size(),
            );
            rest = after;
        }
        Ok(())
    }

    /// The frame's glows into the post pass's glow layer, in display
    /// values, as the game adds them to its frame: its particle shaders
    /// (346, 344) write the texture as stored times the vertex colour (a
    /// key's colour times its brightness factor) times what the air keeps,
    /// and its frame holds display values, so overlapping glows sum there,
    /// past 1, until the composite (526) clips them white. The post pass
    /// merges the layer into the world in display values first of all.
    /// Every additive and translucent draw runs here in the world's order
    /// against its depth: an additive one adds itself, a translucent one
    /// hides the glows behind it by its alpha, as it hides them in the
    /// game's frame.
    fn encode_glows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: &[RecordedDraw],
        work: &mut work::DrawWork,
    ) -> Result<(), BackendError> {
        // The depth without what fades, which lays its own again here.
        if draws.iter().any(RecordedDraw::fades) {
            encoder.copy_texture_to_texture(
                self.depth.scene.as_image_copy(),
                self.depth.depth.as_image_copy(),
                self.depth.depth.size(),
            );
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("glows"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.post.glow_layer(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // Nothing to add when the frame has no glow.
        if !draws
            .iter()
            .any(|d| d.pipeline.blend == BlendKind::Additive || d.beam)
        {
            return Ok(());
        }
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.set_bind_group(3, &self.depth.group, &[]);
        pass.set_bind_group(2, &self.maps_group, &[]);
        self.bind_materials(&mut pass);
        let mut pipeline_now: Option<&PipelineKey> = None;
        let mut run = batch::Run::default();
        let mut laid = None;
        for (i, d) in draws.iter().enumerate() {
            // Skips the look-up for the many draws with no glow-layer
            // pipeline.
            if !in_glow_layer(d.pipeline.blend) || !d.seen {
                continue;
            }
            if d.fades() && laid != Some(d.model) {
                self.lay_model(&mut pass, &draws[i..], &mut run)?;
                pipeline_now = None;
                laid = Some(d.model);
            }
            // The light of what fades is in this layer: heat haze before it
            // shows the rest, and would put this out. Unbent
            // (approximated).
            if laid.is_some() && self.refracts(d) {
                continue;
            }
            let Some(pipeline) = self.glow_pipelines.get(&d.pipeline) else {
                continue;
            };
            work.passes[work::GLOWS].count(d);
            if pipeline_now != Some(&d.pipeline) {
                self.flush(&mut pass, &mut run);
                pass.set_pipeline(pipeline);
                pipeline_now = Some(&d.pipeline);
            }
            self.bind_material(&mut pass, d.material, &mut run);
            self.draw_geometry(&mut pass, d, &mut run)?;
        }
        self.flush(&mut pass, &mut run);
        Ok(())
    }

    /// One world pass over `draws`, the first of which is draw `first` of
    /// the frame. The first pass clears and draws the sky.
    fn encode_world(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky: Vec3,
        draws: &[RecordedDraw],
        clear: bool,
        work: &mut work::DrawWork,
    ) -> Result<(), BackendError> {
        // The first pass lays the opaque surfaces' depth first, so their
        // shading runs once a pixel: each is drawn again where its depth is
        // the depth laid (the nearest, or the last drawn of those as near),
        // which is the surface the depth test kept before. Cut-out and
        // translucent ones draw as before, tested against it.
        let prepass = clear && self.prepass.now();
        if prepass {
            self.encode_depth(encoder, draws, work)?;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.post.hdr,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Linear sky colour; the post pass writes it to the sRGB
                    // frame.
                    load: if clear {
                        wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(sky.x),
                            g: f64::from(sky.y),
                            b: f64::from(sky.z),
                            a: 1.0,
                        })
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth.view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear && !prepass {
                        wgpu::LoadOp::Clear(0.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    // Kept for the copy water reads and for the glows (see
                    // `encode_glows`).
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.frame_group, &[]);
        if clear {
            pass.set_pipeline(&self.sky);
            pass.set_bind_group(1, &self.cloud_group, &[]);
            pass.draw(0..3, 0..1);
        }
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.set_bind_group(3, &self.depth.group, &[]);
        pass.set_bind_group(2, &self.maps_group, &[]);
        self.bind_materials(&mut pass);
        // State is set only when it changes: the queue has sorted the
        // draws so neighbours share pipelines, materials and buffers, and
        // each command costs time to record and submit.
        let mut pipeline_now: Option<&PipelineKey> = None;
        let mut run = batch::Run::default();
        let mut laid = None;
        for (i, d) in draws.iter().enumerate() {
            // Glows draw into the glow layer instead (`encode_glows`).
            if d.pipeline.blend == BlendKind::Additive || !d.seen {
                continue;
            }
            if d.fades() && laid != Some(d.model) {
                self.lay_model(&mut pass, &draws[i..], &mut run)?;
                pipeline_now = None;
                laid = Some(d.model);
            }
            work.passes[if clear { work::WORLD } else { work::WATER }].count(d);
            if pipeline_now != Some(&d.pipeline) {
                let pipeline = match self.equal_pipelines.get(&d.pipeline) {
                    Some(equal) if prepass => equal,
                    _ => &self.pipelines[&d.pipeline],
                };
                self.flush(&mut pass, &mut run);
                pass.set_pipeline(pipeline);
                pipeline_now = Some(&d.pipeline);
            }
            self.bind_material(&mut pass, d.material, &mut run);
            self.draw_geometry(&mut pass, d, &mut run)?;
        }
        self.flush(&mut pass, &mut run);
        Ok(())
    }

    /// The depth of the fading model `draws` starts with, with no colour, so
    /// that blended over it only its nearest surface shows. As the 360, just
    /// before its colour (0x821C4498): what is behind it is drawn by then,
    /// and only what comes after it is hidden by it.
    fn lay_model<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'_>,
        draws: &'a [RecordedDraw],
        run: &mut batch::Run,
    ) -> Result<(), BackendError> {
        self.flush(pass, run);
        let mut pipeline_now: Option<&PipelineKey> = None;
        let model = draws.first().map(|d| d.model);
        let of_it = draws.iter().take_while(|d| Some(d.model) == model);
        for d in of_it.filter(|d| d.fades()) {
            let Some(pipeline) = self.fading_depth_pipelines.get(&d.pipeline) else {
                continue;
            };
            if pipeline_now != Some(&d.pipeline) {
                self.flush(pass, run);
                pass.set_pipeline(pipeline);
                pipeline_now = Some(&d.pipeline);
            }
            self.bind_material(pass, d.material, run);
            self.draw_geometry(pass, d, run)?;
        }
        self.flush(pass, run);
        Ok(())
    }

    /// The depth pre-pass: the opaque draws among `draws`, depth alone,
    /// clearing it first (see `encode_world`).
    fn encode_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: &[RecordedDraw],
        work: &mut work::DrawWork,
    ) -> Result<(), BackendError> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_bind_group(1, &self.draw_group, &[]);
        pass.set_bind_group(2, &self.maps_group, &[]);
        pass.set_bind_group(3, &self.depth.group, &[]);
        self.bind_materials(&mut pass);
        let mut pipeline_now: Option<&PipelineKey> = None;
        let mut run = batch::Run::default();
        for d in draws {
            if !d.seen {
                continue;
            }
            let Some(pipeline) = self.depth_pipelines.get(&d.pipeline) else {
                continue;
            };
            work.passes[work::DEPTH].count(d);
            if pipeline_now != Some(&d.pipeline) {
                self.flush(&mut pass, &mut run);
                pass.set_pipeline(pipeline);
                pipeline_now = Some(&d.pipeline);
            }
            self.draw_geometry(&mut pass, d, &mut run)?;
        }
        self.flush(&mut pass, &mut run);
        Ok(())
    }

    fn encode(
        &self,
        view: &View,
        draws: &[RecordedDraw],
        blobs: &[BlobBox],
        target: &wgpu::TextureView,
    ) -> Result<wgpu::CommandEncoder, BackendError> {
        let l = &view.lighting;
        self.prepass.decide(
            std::time::Instant::now(),
            self.timer
                .as_ref()
                .map_or(0.0, timer::GpuTimer::smoothed_ms),
        );
        let mut cascades = shadow::Cascades::new(
            view,
            l.shadow_direction.unwrap_or(l.sun_direction),
            l.shadow_distance,
        );
        // Every cascade is drawn again each frame, as the game's are; on
        // a lighter schedule (a phone's) the far ones only every few
        // frames, each keeping the matrix it was drawn with meanwhile.
        let mut refresh = [true; shadow::CASCADES];
        if let (Some(c), Some(old)) = (&mut cascades, self.cascades.get()) {
            for (i, fresh) in refresh.iter_mut().enumerate() {
                if !self.shadow_schedule.due(i, self.frames) {
                    c.keep(&old, i);
                    *fresh = false;
                }
            }
        }
        self.cascades.set(cascades);
        // No clouds without their noise on the card.
        let noise = l
            .clouds
            .noise
            .filter(|_| l.clouds.any())
            .and_then(|t| self.textures.get(t.0).ok());
        let frame = FrameUniforms {
            view_proj: (view.projection * view.view).to_cols_array(),
            eye: view.eye().extend(1.0).to_array(),
            sun_dir: l.sun_direction.extend(0.0).to_array(),
            sun_color: l
                .sun_color
                .extend(if l.gamma_light { 1.0 } else { 0.0 })
                .to_array(),
            sky: l.sky_color.extend(l.fog_density).to_array(),
            ambient_cube: l.ambient_cube.map(|c| c.extend(0.0).to_array()),
            rim: l.rim_color.extend(l.rim_threshold).to_array(),
            view_dir: (-view.view.inverse().z_axis.truncate())
                .normalize_or_zero()
                .extend(self.started.elapsed().as_secs_f32())
                .to_array(),
            shadow: cascades.map_or([[0.0; 16]; shadow::CASCADES], |c| {
                c.matrices.map(|m| m.to_cols_array())
            }),
            shadow_splits: cascades.map_or([0.0; 4], |c| c.splits),
            shadow_texels: cascades.map_or([0.0; 4], |c| c.texels),
            // Each turned back by itself: the product's own inverse is
            // rounded more, far from the world's middle.
            inv_view_proj: (view.view.inverse() * view.projection.inverse()).to_cols_array(),
            rayleigh: l.haze.rayleigh.extend(l.haze.g).to_array(),
            mie: l.haze.mie.extend(l.haze.inscattering).to_array(),
            scatter: [
                l.haze.extinction,
                l.haze.rayleigh_height,
                l.haze.mie_height,
                l.haze.density,
            ],
            clouds: [
                l.clouds.underside(),
                l.clouds.depth(),
                crate::clouds::MAP_PER_METRE,
                if noise.is_some() { 1.0 } else { 0.0 },
            ],
            cloud_light: [
                l.clouds.held_phase()[0],
                l.clouds.held_phase()[1],
                l.clouds.light_blend,
                l.clouds.darkness(),
            ],
            water_ramp: l
                .water_ramp
                .map_or([[0.0; 4]; 4], |r| r.map(|c| c.to_array())),
            water_depth: [
                if l.water_ramp.is_some() { 1.0 } else { 0.0 },
                crate::WATER_RAMP_DEPTH,
                0.0,
                0.0,
            ],
            cloud_tone: l.clouds.tone.extend(0.0).to_array(),
            haze_layers: l.haze.layers.unwrap_or([0.0; 4]),
            cloud_opacity: l.clouds.opacity_ramp(),
            surface: [
                0.0,
                l.beam_gain,
                if std::env::var("M2_GROUND_SPACE").is_ok_and(|v| v == "linear") {
                    1.0
                } else {
                    0.0
                },
                0.0,
            ],
            sky_fit: [
                0.0,
                // `M2_SKY_DEBUG=<n>` paints the sky with one stage of its
                // sum (see `fs_sky`), to find where colour goes astray.
                std::env::var("M2_SKY_DEBUG")
                    .ok()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.0),
                0.0,
                0.0,
            ],
            glint_fit: [
                env_f32("M2_GLINT_GAIN").unwrap_or(1.0),
                env_f32("M2_GLINT_POWER").unwrap_or(0.0),
                env_f32("M2_WAVE_KEEP").unwrap_or(0.0),
                l.monochrome.map_or(0.0, |m| m.w),
            ],
            cloud_fade: {
                let [near, far] = crate::Clouds::fade();
                [near, far, 0.0, 0.0]
            },
            mirror: {
                let mode = std::env::var("M2_SEA_MIRROR").unwrap_or_default();
                [
                    if mode == "off" { 0.0 } else { 1.0 },
                    mode.parse::<f32>().unwrap_or(1.0),
                    env_f32("M2_SEA_MIRROR_REACH").unwrap_or(SEA_MIRROR_REACH),
                    0.0,
                ]
            },
            lights: {
                let mut rows = [[0.0f32; 4]; 2 * POINT_LIGHTS];
                for (i, p) in l.point_lights.iter().enumerate() {
                    rows[i * 2] = p.position.extend(p.inner).to_array();
                    rows[i * 2 + 1] = p.color.extend(p.outer).to_array();
                }
                rows
            },
            light_info: [
                l.point_lights.iter().filter(|p| p.outer > 0.0).count() as f32,
                0.0,
                0.0,
                0.0,
            ],
            sun_disc: l.sun_disc.extend(SUN_DISC_COS).to_array(),
        };
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut work = work::DrawWork {
            frames: 1,
            unseen: draws.iter().filter(|d| !d.seen).count() as u64,
            ..work::DrawWork::default()
        };
        let timer = self.timer.as_ref();
        if let Some(t) = timer {
            t.begin(&mut encoder);
        }
        if let Some(cascades) = &cascades {
            self.encode_shadows(&mut encoder, &frame, cascades, refresh, draws, &mut work)?;
        }
        let mark = |encoder: &mut wgpu::CommandEncoder, stage: usize| {
            if let Some(t) = timer {
                t.mark(encoder, stage);
            }
        };
        mark(&mut encoder, 0);
        if let Some(noise) = noise {
            self.encode_cloud_map(&mut encoder, &l.clouds.map_params(), &noise.view);
        }
        // Water reads the depth of what lies beneath it, and water and
        // refracting surfaces the colour behind them, so the world is
        // drawn in two passes split at the first such draw, with the
        // depth buffer and colour copied between them.
        // The depth copied is the solids' alone: the glows, drawn in the
        // same order after the world, start from it again when something
        // fades and lays its depth among them (`encode_glows`).
        let split = draws
            .iter()
            .position(|d| d.fades() || self.reads_the_frame(d))
            .unwrap_or(draws.len());
        self.encode_world(&mut encoder, l.sky_color, &draws[..split], true, &mut work)?;
        // The dark patches under people and vehicles read the solid world's
        // depth too, and leave it as it is.
        if split < draws.len() || !blobs.is_empty() {
            encoder.copy_texture_to_texture(
                self.depth.depth.as_image_copy(),
                self.depth.scene.as_image_copy(),
                self.depth.depth.size(),
            );
        }
        if !blobs.is_empty() {
            self.blobs.encode(
                (&self.device, &self.queue),
                &mut encoder,
                view,
                (
                    &self.depth.scene.create_view(&Default::default()),
                    &self.post.hdr,
                ),
                blobs,
                |t| self.textures.get(t.0).ok().map(|t| &t.view),
            );
        }
        mark(&mut encoder, 1);
        if split < draws.len() {
            encoder.copy_texture_to_texture(
                self.post.hdr_texture.as_image_copy(),
                self.depth.color.as_image_copy(),
                self.depth.color.size(),
            );
            self.encode_seen_through(&mut encoder, l.sky_color, &draws[split..], &mut work)?;
        }
        mark(&mut encoder, 2);
        self.encode_glows(&mut encoder, draws, &mut work)?;
        let (mut all, _) = self.work.get();
        all.add(&work);
        self.work.set((all, work));
        mark(&mut encoder, 3);
        // The sun flare: its texture, and where its point (the sun's way
        // times SUN_FLARE_DISTANCE, as the game's code places it) lands
        // on screen, when in front and its square overlaps the screen.
        if let Some(h) = l.flare_map
            && let Ok(t) = self.textures.get(h.0)
        {
            self.post.set_flare_map(&self.device, h, &t.view);
        }
        let sun = {
            let point = -l.sun_direction.normalize_or_zero() * post::SUN_FLARE_DISTANCE;
            let clip = view.projection * view.view * point.extend(1.0);
            (clip.w > 0.0 && l.flare_map.is_some())
                .then(|| {
                    let ndc = clip.truncate().truncate() / clip.w;
                    [(ndc.x + 1.0) * 0.5, 0.5 - 0.5 * ndc.y]
                })
                .filter(|[x, y]| {
                    let (w, h) = self.size();
                    let (w, h) = (w as f32, h as f32);
                    let half = 0.41 * h;
                    x * w + half >= 0.0
                        && x * w - half <= w
                        && y * h + half >= 0.0
                        && y * h - half <= h
                })
        };
        self.post.set_projection(&view.projection);
        self.post.set_near_far(view.near, view.far);
        self.post
            .set_view_projection(view.projection * view.view, self.repeated_frame);
        // The screen overlay: its texture, and the view it is laid out by.
        if let Some(o) = l.screen_overlay
            && let Ok(t) = self.textures.get(o.map.0)
        {
            self.post.set_rain_map(&self.device, o.map, &t.view);
        }
        let forward = -view.view.inverse().z_axis.truncate();
        self.post.set_overlay_view(forward, &view.projection);
        self.post.encode(&self.queue, &mut encoder, l, target, sun);
        mark(&mut encoder, 4);
        if let Some(t) = timer {
            t.end(&mut encoder);
        }
        if let Some(t) = timer {
            t.finished();
        }
        Ok(encoder)
    }
}

/// Without the check wgpu runs on each indirect draw's arguments: they are
/// the renderer's own, and only used where the check has nothing to mend
/// ([`batch::Indirect::supported`]).
fn instance_descriptor(mut descriptor: wgpu::InstanceDescriptor) -> wgpu::InstanceDescriptor {
    descriptor
        .flags
        .remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    descriptor
}

/// Keeps the GPU's driver in the process from the first headless backend to
/// the program's end. Tests make and drop one after another, and a driver
/// loaded and unloaded each time now and then ended the test program with
/// an access violation (`docs/m2-render-test-crash.md`).
fn keep_driver_loaded(instance: &wgpu::Instance, adapter: &wgpu::Adapter) {
    static KEPT: std::sync::Once = std::sync::Once::new();
    // Two handles, no device: nothing is kept on the GPU.
    KEPT.call_once(|| std::mem::forget((instance.clone(), adapter.clone())));
}

/// The window system `window` is on, as the adapter pick needs it.
fn window_system(window: &impl wgpu::rwh::HasDisplayHandle) -> pick::WindowSystem {
    match window.display_handle().map(|h| h.as_raw()) {
        Ok(wgpu::rwh::RawDisplayHandle::Wayland(_)) => pick::WindowSystem::Wayland {
            x11: std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()),
        },
        _ => pick::WindowSystem::Other,
    }
}

/// Every adapter wgpu offers, and each as the pick sees it.
async fn adapters(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> (Vec<wgpu::Adapter>, Vec<pick::Candidate>) {
    let adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
    let cands = adapters
        .iter()
        .map(|a| {
            let i = a.get_info();
            pick::Candidate {
                name: i.name,
                pci_bus_id: i.device_pci_bus_id,
                backend: format!("{:?}", i.backend),
                cpu: i.device_type == wgpu::DeviceType::Cpu,
                discrete: i.device_type == wgpu::DeviceType::DiscreteGpu,
                usable: surface.is_none_or(|s| a.is_surface_supported(s)),
            }
        })
        .collect();
    (adapters, cands)
}

fn log_adapters(cands: &[pick::Candidate], system: pick::WindowSystem) {
    for line in pick::report(cands, system) {
        eprintln!("gpu: {line}");
    }
}

/// wgpu's own high-performance pick among those that can draw to `surface`.
async fn default_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, BackendError> {
    instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface,
            apply_limit_buckets: false,
        })
        .await
        .map_err(device_error)
}

async fn open(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    system: pick::WindowSystem,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), BackendError> {
    let mut chosen = pick::choice();
    // Linux lists its adapters at every start: which cards a window can
    // take depends on the window system and the drivers there.
    let linux_window = cfg!(target_os = "linux") && surface.is_some();
    let adapter = match &chosen {
        // `--gpu` / `M2_GPU`: that adapter, or an error naming the ones
        // there are (a check pinned to a GPU must not quietly run on
        // another). On Wayland, see [`pick::choose`].
        Some(sel) => {
            let (adapters, cands) = adapters(instance, surface).await;
            let choice = pick::choose(&cands, &pick::Selector::parse(sel), system);
            if !matches!(choice, pick::Choice::Use(_)) || pick::left_out(&cands) || linux_window {
                log_adapters(&cands, system);
            }
            match choice {
                pick::Choice::Use(i) => adapters
                    .into_iter()
                    .nth(i)
                    .ok_or_else(|| BackendError::Device("adapter list changed".into()))?,
                pick::Choice::X11(why) => return Err(BackendError::NeedsX11(why)),
                pick::Choice::Default(why) => {
                    eprintln!("gpu: {why}");
                    chosen = None;
                    default_adapter(instance, surface).await?
                }
                pick::Choice::Fail(e) => {
                    return Err(BackendError::Device(format!("--gpu {sel}: {e}")));
                }
            }
        }
        None => {
            let adapter = default_adapter(instance, surface).await;
            // wgpu's pick drops an adapter the window can't take without a
            // word; Linux is where that happens.
            if linux_window {
                let (_, cands) = adapters(instance, surface).await;
                log_adapters(&cands, system);
                if let Some(hint) = pick::hint(&cands, system) {
                    eprintln!("gpu: {hint}");
                }
            }
            adapter?
        }
    };
    {
        let i = adapter.get_info();
        eprintln!(
            "gpu: using {} ({:?}, bus {}){}",
            i.name,
            i.backend,
            if i.device_pci_bus_id.is_empty() {
                "?"
            } else {
                i.device_pci_bus_id.as_str()
            },
            chosen.map_or_else(
                || " (default pick)".to_string(),
                |s| format!(" (chosen by --gpu {s})")
            )
        );
    }
    // The materials' texture array as long as the adapter allows (a phone
    // may allow fewer than MAX_TEXTURES; asking for more fails the device).
    let textures = texture_capacity(adapter.limits().max_binding_array_elements_per_shader_stage);
    if textures < MAX_TEXTURES {
        eprintln!(
            "gpu: {} allows {textures} textures in the materials' array (of {MAX_TEXTURES})",
            adapter.get_info().name
        );
    }
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("m2"),
            // Timestamps for the frame timer, where the adapter has them;
            // arrays of textures for the materials' maps (`TextureSlots`).
            // And the driver's pipeline cache, where it keeps one (Vulkan).
            required_features: (adapter.features()
                & (timer::features()
                    | wgpu::Features::PIPELINE_CACHE
                    | wgpu::Features::INDIRECT_FIRST_INSTANCE
                    | material_table_features()))
                | maps_features(),
            // Five groups: frame, draw, material, scene and the materials'
            // maps.
            required_limits: wgpu::Limits {
                max_bind_groups: 5,
                // The textures and the samplers.
                max_binding_array_elements_per_shader_stage: textures + SAMPLERS as u32,
                max_binding_array_sampler_elements_per_shader_stage: SAMPLERS as u32,
                ..wgpu::Limits::default()
            }
            .using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(device_error)?;
    Ok((adapter, device, queue))
}

/// What the frame's bind group binds besides its uniforms and the
/// reflection cube.
#[derive(Debug)]
struct FrameBinds {
    layout: wgpu::BindGroupLayout,
    shadow_map: wgpu::TextureView,
    shadow_sampler: wgpu::Sampler,
    cube_sampler: wgpu::Sampler,
}

impl FrameBinds {
    /// The frame group over `uniforms`, shiny surfaces mirroring `cube`.
    fn group(
        &self,
        device: &wgpu::Device,
        uniforms: &wgpu::Buffer,
        cube: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let cube = cube.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let entries = [
            uniforms.as_entire_binding(),
            wgpu::BindingResource::TextureView(&self.shadow_map),
            wgpu::BindingResource::Sampler(&self.shadow_sampler),
            wgpu::BindingResource::TextureView(&cube),
            wgpu::BindingResource::Sampler(&self.cube_sampler),
        ];
        let entries: Vec<_> = (0..)
            .zip(entries)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &self.layout,
            entries: &entries,
        })
    }
}

/// An empty cube `size` texels wide with `mips` mips, its texels display
/// values (sampled as stored).
fn cube_texture(device: &wgpu::Device, size: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("reflection cube"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl RenderBackend for WgpuBackend {
    fn set_reflection_map(
        &mut self,
        size: u32,
        faces: &[Vec<Vec<u8>>; 6],
    ) -> Result<(), BackendError> {
        let desc = TextureDesc {
            width: size,
            height: size,
            format: TextureFormat::Rgba8Unorm,
        };
        let mips = faces[0].len();
        for face in faces {
            let chain: Vec<&[u8]> = face.iter().map(Vec::as_slice).collect();
            desc.validate(&chain)?;
            if face.len() != mips || mips < 2 {
                return Err(BackendError::Texture(format!(
                    "a reflection cube's faces need one count of mips, two or more: {} and {mips}",
                    face.len()
                )));
            }
        }
        let cube = cube_texture(&self.device, size, mips as u32);
        for (layer, face) in (0..).zip(faces) {
            for (level, data) in (0..).zip(face) {
                let (w, h) = desc.mip_size(level);
                // Straight to the queue: set as the world opens, once.
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &cube,
                        mip_level: level,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.frame_group = self
            .frame_binds
            .group(&self.device, &self.frame_buffer, &cube);
        Ok(())
    }

    fn prepare_pipeline(&mut self, spec: &crate::PipelineSpec) -> Result<bool, BackendError> {
        let before = self.pipelines.len() + self.shadow_pipelines.len();
        match spec {
            crate::PipelineSpec::Draw {
                layout,
                topology,
                strip_index,
                blend,
                double_sided,
                depth_bias,
            } => {
                wgpu_topology(*topology)?;
                let key = PipelineKey {
                    layout: self.layouts.id(layout),
                    topology: *topology,
                    strip_index: *strip_index,
                    blend: (*blend).into(),
                    double_sided: *double_sided,
                    depth_bias: *depth_bias,
                };
                self.ensure_pipeline(&key)?;
            }
            crate::PipelineSpec::Shadow {
                layout,
                topology,
                strip_index,
                masked,
            } => {
                wgpu_topology(*topology)?;
                let key = ShadowKey {
                    layout: self.layouts.id(layout),
                    topology: *topology,
                    strip_index: *strip_index,
                    masked: *masked,
                };
                self.ensure_shadow_pipeline(&key)?;
            }
        }
        Ok(self.pipelines.len() + self.shadow_pipelines.len() > before)
    }

    fn create_vertex_buffer(
        &mut self,
        desc: &VertexBufferDesc,
        initial: Option<&[u8]>,
    ) -> Result<VertexBufferHandle, BackendError> {
        let size = desc.size_in_bytes();
        let data = match initial {
            Some(bytes) if bytes.len() as u64 != size => {
                return Err(BackendError::InitialDataSize {
                    expected: size,
                    actual: bytes.len() as u64,
                });
            }
            Some(bytes) => padded(bytes),
            None => vec![0; size.next_multiple_of(4).max(4) as usize].into(),
        };
        let stride = u64::from(desc.layout.stride().max(1));
        let pool = self
            .vertex_pools
            .entry(stride as u32)
            .or_insert_with(|| Pool::new(wgpu::BufferUsages::VERTEX));
        let range = pool.take(
            &self.device,
            &mut self.next_page,
            data.len() as u64,
            lcm(stride, 4),
        );
        let buffer = pool.buffer(range.page).expect("just taken");
        self.submitter.write_buffer(buffer, range.offset, &data);
        let layout = self.layouts.id(&desc.layout);
        Ok(VertexBufferHandle(self.vertex_buffers.insert(
            VertexBuffer {
                desc: desc.clone(),
                layout,
                range,
                base_vertex: (range.offset / stride) as u32,
                bounds: initial.and_then(|b| shadow::bounds(&desc.layout, b)),
            },
        )))
    }

    fn create_index_buffer(
        &mut self,
        desc: &IndexBufferDesc,
        initial: Option<&[u8]>,
    ) -> Result<IndexBufferHandle, BackendError> {
        let size = desc.size_in_bytes();
        let shadow = match initial {
            Some(bytes) if bytes.len() as u64 != size => {
                return Err(BackendError::InitialDataSize {
                    expected: size,
                    actual: bytes.len() as u64,
                });
            }
            Some(bytes) => bytes.to_vec(),
            None => vec![0; size as usize],
        };
        let mut contents = shadow.clone();
        contents.resize(shadow.len().next_multiple_of(4).max(4), 0);
        let size = index_bytes(desc.format);
        let pool = self
            .index_pools
            .entry(desc.format)
            .or_insert_with(|| Pool::new(wgpu::BufferUsages::INDEX));
        let range = pool.take(&self.device, &mut self.next_page, contents.len() as u64, 4);
        let buffer = pool.buffer(range.page).expect("just taken");
        self.submitter.write_buffer(buffer, range.offset, &contents);
        Ok(IndexBufferHandle(self.index_buffers.insert(IndexBuffer {
            desc: *desc,
            range,
            first_index: (range.offset / size) as u32,
            shadow,
        })))
    }

    fn write_vertex_buffer(
        &mut self,
        buffer: VertexBufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), BackendError> {
        let vb = self.vertex_buffers.get_mut(buffer.0)?;
        let size = vb.desc.size_in_bytes();
        let len = data.len() as u64;
        if offset.checked_add(len).is_none_or(|end| end > size) {
            return Err(BackendError::WriteOutOfBounds { offset, len, size });
        }
        if !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(BackendError::Unsupported(
                "vertex writes not aligned to 4 bytes",
            ));
        }
        // Its positions may have moved anywhere.
        vb.bounds = None;
        let stride = vb.desc.layout.stride().max(1);
        let range = vb.range;
        let page = self
            .vertex_pools
            .get(&stride)
            .and_then(|p| p.buffer(range.page));
        let page = page.ok_or(BackendError::Unsupported("vertex page gone"))?;
        self.submitter
            .write_buffer(page, range.offset + offset, data);
        Ok(())
    }

    fn write_index_buffer(
        &mut self,
        buffer: IndexBufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), BackendError> {
        let ib = self.index_buffers.get_mut(buffer.0)?;
        let size = ib.shadow.len() as u64;
        let len = data.len() as u64;
        let end = match offset.checked_add(len) {
            Some(end) if end <= size => end,
            _ => return Err(BackendError::WriteOutOfBounds { offset, len, size }),
        };
        ib.shadow[offset as usize..end as usize].copy_from_slice(data);
        let start = offset / 4 * 4;
        let stop = end.next_multiple_of(4);
        let mut upload = ib.shadow[start as usize..(stop.min(size)) as usize].to_vec();
        upload.resize((stop - start) as usize, 0);
        let (format, range) = (ib.desc.format, ib.range);
        let page = self
            .index_pools
            .get(&format)
            .and_then(|p| p.buffer(range.page));
        let page = page.ok_or(BackendError::Unsupported("index page gone"))?;
        self.submitter
            .write_buffer(page, range.offset + start, &upload);
        Ok(())
    }

    fn destroy_vertex_buffer(&mut self, buffer: VertexBufferHandle) -> Result<(), BackendError> {
        let b = self.vertex_buffers.remove(buffer.0)?;
        if let Some(pool) = self.vertex_pools.get_mut(&b.desc.layout.stride().max(1)) {
            pool.give(b.range);
        }
        Ok(())
    }

    fn destroy_index_buffer(&mut self, buffer: IndexBufferHandle) -> Result<(), BackendError> {
        let b = self.index_buffers.remove(buffer.0)?;
        if let Some(pool) = self.index_pools.get_mut(&b.desc.format) {
            pool.give(b.range);
        }
        Ok(())
    }

    fn create_texture(
        &mut self,
        desc: &TextureDesc,
        mips: &[&[u8]],
    ) -> Result<TextureHandle, BackendError> {
        desc.validate(mips)?;
        let max = self.device.limits().max_texture_dimension_2d;
        if desc.width > max || desc.height > max {
            return Err(BackendError::Texture(format!(
                "{}x{} exceeds the device limit of {max}",
                desc.width, desc.height
            )));
        }
        let format = match desc.format {
            TextureFormat::Rgba8Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            TextureFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("texture"),
            size: wgpu::Extent3d {
                width: desc.width,
                height: desc.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, data) in mips.iter().enumerate() {
            let (w, h) = desc.mip_size(level as u32);
            self.submitter.write_texture(
                &texture,
                level as u32,
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&Default::default());
        let bytes = mips.iter().map(|m| m.len() as u64).sum();
        Ok(TextureHandle(self.textures.insert(Texture { view, bytes })))
    }

    fn destroy_texture(&mut self, texture: TextureHandle) -> Result<(), BackendError> {
        // The GPU texture is freed once no material bind group holds it.
        self.textures.remove(texture.0).map(drop)
    }

    fn remove_material(&mut self, id: MaterialId) -> Result<(), BackendError> {
        if let Some(old) = self.materials.remove(&id) {
            self.let_go(&old);
        }
        Ok(())
    }

    fn set_material(&mut self, id: MaterialId, desc: &MaterialDesc) -> Result<(), BackendError> {
        // Its maps, in `Material::textures`' order; every one must exist
        // before any place is taken.
        let handles = [
            desc.texture,
            desc.detail.map(|d| d.texture),
            desc.specular
                .and_then(|s| s.map)
                .or(desc.emissive.and_then(|e| e.map)),
            desc.normal_map.map(|n| n.texture),
            desc.layers[0].map(|l| l.texture),
            desc.layers[1].map(|l| l.texture),
            desc.layers[2].map(|l| l.texture),
            desc.layers[3].map(|l| l.texture),
        ];
        for h in handles.iter().flatten() {
            self.textures.get(h.0)?;
        }
        let mut textures = [0u32; 8];
        for (slot, h) in textures.iter_mut().zip(handles) {
            let view = h
                .and_then(|h| self.textures.get(h.0).ok())
                .map(|t| t.view.clone());
            *slot = self
                .texture_slots
                .acquire(h, || view.expect("checked above"));
        }
        let old = self.materials.remove(&id);
        let slot = match &old {
            Some(old) => old.slot,
            None => match self.material_records.free.pop() {
                Some(slot) => slot,
                None => self.material_records.records.len() as u32,
            },
        };
        if let Some(old) = &old {
            // Its old maps' holds, after the new ones were taken (a map it
            // keeps keeps its place).
            for &t in &old.textures {
                self.texture_slots.release(t);
            }
        }
        self.write_material(slot, Self::material_uniforms(desc, textures));
        self.materials.insert(
            id,
            Material {
                desc: *desc,
                slot,
                textures,
            },
        );
        Ok(())
    }

    fn live_buffers(&self) -> LiveBuffers {
        LiveBuffers {
            vertex: self.vertex_buffers.live,
            index: self.index_buffers.live,
            texture: self.textures.live,
        }
    }

    fn begin_frame(&mut self, view: &View) -> Result<(), BackendError> {
        if self.frame.is_some() {
            return Err(BackendError::FrameAlreadyOpen);
        }
        // The last frame's lists, emptied, so a frame doesn't grow them
        // from nothing (megabytes copied and mapped afresh each frame).
        let (draws, uniforms, slots, palette) = self.spare.take().unwrap_or_default();
        self.frame = Some(OpenFrame {
            view: *view,
            frustum: Frustum::from_view_proj(view.projection * view.view),
            draws,
            uniforms,
            slots,
            palette,
            blobs: Vec::new(),
        });
        Ok(())
    }

    fn set_skin(&mut self, matrices: &[Mat4]) -> Result<SkinHandle, BackendError> {
        let frame = self
            .frame
            .as_mut()
            .ok_or(BackendError::NotInFrame("set_skin"))?;
        let handle = SkinHandle {
            frame: self.frames,
            first: frame.palette.len() as u32,
            count: matrices.len() as u32,
        };
        frame
            .palette
            .extend(matrices.iter().map(|m| m.to_cols_array()));
        Ok(handle)
    }

    fn next_model(&mut self) {
        self.model = self.model.wrapping_add(1);
    }

    fn draw(&mut self, call: &DrawCall) -> Result<(), BackendError> {
        if self.frame.is_none() {
            return Err(BackendError::NotInFrame("draw"));
        }
        let vb = self.vertex_buffers.get(call.vertex_buffer.0)?;
        match call.geometry {
            Geometry::Vertices { first, count } => check_range(first, count, vb.desc.vertex_count)?,
            Geometry::Indexed {
                buffer,
                first,
                count,
                ..
            } => check_range(
                first,
                count,
                self.index_buffers.get(buffer.0)?.desc.index_count,
            )?,
        }
        let (first, count) = match call.skin {
            Some(skin) => {
                if skin.frame != self.frames {
                    return Err(BackendError::StaleSkin {
                        skin_frame: skin.frame,
                        frame: self.frames,
                    });
                }
                let available = self.frame.as_ref().map_or(0, |f| f.palette.len() as u32);
                check_range(skin.first, skin.count, available)?;
                (skin.first, skin.count)
            }
            None => (0, 0),
        };
        let (instance_first, instances) = match call.instances {
            Some(range) => {
                if range.frame != self.frames {
                    return Err(BackendError::StaleSkin {
                        skin_frame: range.frame,
                        frame: self.frames,
                    });
                }
                let available = self.frame.as_ref().map_or(0, |f| f.palette.len() as u32);
                check_range(range.first, range.count, available)?;
                (range.first, range.count)
            }
            None => (0, 0),
        };
        let key = self.pipeline_key(call)?;
        // `M2_SKIP_DRAWS=opaque,masked,translucent,additive` leaves those
        // kinds of draw out (to see what covers the sky).
        if skipped(key.blend) {
            return Ok(());
        }
        self.ensure_pipeline(&key)?;
        let caster = self.caster(call, &key, instance_first, instances)?;
        // Skinned vertices go where their bones do, and instances were
        // chosen by who drew them: those two always draw.
        let round = self.vertex_buffers.get(call.vertex_buffer.0)?.bounds;
        // Faded away altogether it only casts (0x821C7F88 leaves a model of
        // opacity 0 out of the view's draws, not of the shadows').
        let gone = key.blend == BlendKind::Fading && call.tint[3] <= 0.0;
        let seen = match (round, &self.frame) {
            _ if gone => false,
            (Some(round), Some(frame))
                if self.view_cull && call.skin.is_none() && call.instances.is_none() =>
            {
                let (centre, radius) = work::placed(call.world, round);
                frame.frustum.sees(centre, radius)
            }
            _ => true,
        };
        // One that only casts is left out of every pass but the shadows'.
        let shadow_only = self
            .materials
            .get(&call.material)
            .is_some_and(|m| m.desc.shadow_only);
        let seen = seen && !shadow_only;
        let material_slot = self.material_slot(call.material);
        // Blended on display values: its light goes into the glow layer.
        let on_display = call.surface.display_blend && key.blend == BlendKind::Translucent;
        let beam = on_display
            || key.blend == BlendKind::Fading
            || self
                .materials
                .get(&call.material)
                .is_some_and(|m| m.desc.beam);
        let frame = self.frame.as_mut().expect("checked above");
        let uniforms = &mut frame.uniforms;
        uniforms.extend_from_slice(bytemuck::cast_slice(&call.world.to_cols_array()));
        uniforms.extend_from_slice(bytemuck::cast_slice(&[
            first,
            count,
            instance_first,
            instances,
        ]));
        uniforms.extend_from_slice(bytemuck::cast_slice(&[
            call.uv_offset[0],
            call.uv_offset[1],
            f32::from(
                u8::from(call.beams_lit) | u8::from(call.moved) << 1 | u8::from(on_display) << 2,
            ),
            call.surface.opacity.unwrap_or(-1.0),
        ]));
        uniforms.extend_from_slice(bytemuck::cast_slice(&call.tint));
        let given = |c: Option<[f32; 3]>| c.map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0]);
        uniforms.extend_from_slice(bytemuck::cast_slice(&given(call.surface.direct)));
        uniforms.extend_from_slice(bytemuck::cast_slice(&given(call.surface.specular)));
        uniforms.extend_from_slice(bytemuck::cast_slice(&given(call.surface.ambient)));
        uniforms.extend_from_slice(bytemuck::cast_slice(&given(call.surface.emissive)));
        let rows = call.surface.uv.map_or([[0.0; 4]; 2], |[a, b]| {
            [[a[0], a[1], a[2], 1.0], [b[0], b[1], b[2], 0.0]]
        });
        // The fragment stage finds its material's record by the last.
        let mut rows = rows;
        rows[1][3] = if self.material_table {
            (material_slot % MATERIAL_WINDOW) as f32
        } else {
            0.0
        };
        uniforms.extend_from_slice(bytemuck::cast_slice(&rows));
        let index = frame.draws.len() as u32;
        let first_slot = frame.slots.len() as u32;
        frame
            .slots
            .extend((0..instances.max(1)).map(|i| [index, i]));
        frame.draws.push(RecordedDraw {
            pipeline: key,
            vertex_buffer: call.vertex_buffer,
            geometry: call.geometry,
            material: call.material,
            instances: instances.max(1),
            first_slot,
            caster,
            beam,
            seen,
            model: self.model,
        });
        Ok(())
    }

    fn draw_blobs(&mut self, boxes: &[BlobBox]) -> Result<(), BackendError> {
        let frame = self
            .frame
            .as_mut()
            .ok_or(BackendError::NotInFrame("draw_blobs"))?;
        for b in boxes {
            self.textures.get(b.texture.0)?;
        }
        frame.blobs.extend_from_slice(boxes);
        Ok(())
    }

    fn end_frame(&mut self) -> Result<(), BackendError> {
        self.finish_frame(None)
    }
}

/// Where an overlay (a HUD, a menu) draws, after the world and before the
/// frame is shown. The colour target holds the finished world; there is no
/// depth. The view is the frame's gamma (non-sRGB) one where it can be, so
/// the overlay's see-through colours blend over the world in gamma, as the
/// game's Direct3D 9 interface does: the pause menu's black at 192 of 255
/// leaves a quarter of the world's brightness (footage, playtest 3 frames
/// 52-56 at 1:42-1:50: 80 -> 17 over the top rows), where blending in
/// linear light left half (gap-list renderer round).
#[derive(Debug)]
pub struct OverlayTarget<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub view: &'a wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    /// Width and height in pixels.
    pub size: (u32, u32),
}

/// What the backend holds on the GPU of what it was given
/// ([`WgpuBackend::memory`]): its live buffers' and textures' bytes, and
/// how many materials it keeps (each holds its textures' views, so a
/// texture destroyed while a material still names it stays in memory).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuMemory {
    pub vertex_buffers: usize,
    pub vertex_bytes: u64,
    pub index_buffers: usize,
    pub index_bytes: u64,
    pub textures: usize,
    pub texture_bytes: u64,
    pub materials: usize,
    /// The pages the buffers are in ([`Pool`]), whole.
    pub pages: usize,
    pub page_bytes: u64,
    /// The index buffers' copies kept in memory.
    pub index_copy_bytes: u64,
}

impl WgpuBackend {
    /// What it holds on the GPU of what it was given, for the log.
    pub fn memory(&self) -> GpuMemory {
        fn live<T>(p: &Slots<T>) -> impl Iterator<Item = &T> {
            p.slots.iter().filter_map(|s| s.1.as_ref())
        }
        let pages = || {
            let pools = self.vertex_pools.values().chain(self.index_pools.values());
            pools.flat_map(|p| &p.pages)
        };
        GpuMemory {
            vertex_buffers: self.vertex_buffers.live,
            vertex_bytes: live(&self.vertex_buffers).map(|b| b.range.len).sum(),
            index_buffers: self.index_buffers.live,
            index_bytes: live(&self.index_buffers).map(|b| b.range.len).sum(),
            textures: self.textures.live,
            texture_bytes: live(&self.textures).map(|t| t.bytes).sum(),
            materials: self.materials.len(),
            pages: pages().count(),
            page_bytes: pages().map(|p| p.1.size()).sum(),
            index_copy_bytes: live(&self.index_buffers)
                .map(|b| b.shadow.capacity() as u64)
                .sum(),
        }
    }

    /// The bytes texture `texture` holds on the GPU (its mips as
    /// uploaded), or `None` if it is not live: to share the GPU memory
    /// line out among the models holding each texture.
    pub fn texture_bytes(&self, texture: crate::TextureHandle) -> Option<u64> {
        self.textures.get(texture.0).ok().map(|t| t.bytes)
    }

    /// The pipelines made on first use since last taken, the time they
    /// took, and how many in all ([`crate::PipelineWork`]).
    pub fn take_pipeline_work(&mut self) -> crate::PipelineWork {
        self.pipeline_work.take()
    }

    /// Every pipeline built so far, described for the next run
    /// ([`crate::PipelineSpec`]).
    pub fn used_pipelines(&self) -> Vec<crate::PipelineSpec> {
        let draws = self.pipelines.keys().map(|k| crate::PipelineSpec::Draw {
            layout: self.layouts.get(k.layout).clone(),
            topology: k.topology,
            strip_index: k.strip_index,
            blend: k.blend.into(),
            double_sided: k.double_sided,
            depth_bias: k.depth_bias,
        });
        let shadows = self
            .shadow_pipelines
            .keys()
            .map(|k| crate::PipelineSpec::Shadow {
                layout: self.layouts.get(k.layout).clone(),
                topology: k.topology,
                strip_index: k.strip_index,
                masked: k.masked,
            });
        draws.chain(shadows).collect()
    }

    /// The name the driver's pipeline cache data is kept under: none
    /// where this device keeps no such cache.
    pub fn pipeline_cache_key(&self) -> Option<String> {
        if !self
            .device
            .features()
            .contains(wgpu::Features::PIPELINE_CACHE)
        {
            return None;
        }
        wgpu::util::pipeline_cache_key(&self.adapter.get_info())
    }

    /// Starts the driver's pipeline cache (where the device keeps one),
    /// from `data` that a previous run's
    /// [`pipeline_cache_data`](Self::pipeline_cache_data) gave under the
    /// same [`pipeline_cache_key`](Self::pipeline_cache_key): whether
    /// there is a cache now. Pipelines built before this are not in it.
    pub fn use_pipeline_cache(&mut self, data: Option<&[u8]>) -> bool {
        if self.pipeline_cache_key().is_none() {
            return false;
        }
        // SAFETY: `data` is only ever bytes this backend's
        // `pipeline_cache_data` returned on an earlier run, saved by the
        // caller under this adapter's `pipeline_cache_key` with a length
        // and checksum it verifies before passing them on (m2-alpha's
        // `warmup`); wgpu checks the adapter and driver its header names
        // and, with `fallback`, starts empty when they don't match.
        let cache = unsafe {
            self.device
                .create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                    label: Some("pipelines"),
                    data,
                    fallback: true,
                })
        };
        self.pipeline_cache = Some(cache);
        true
    }

    /// The driver's pipeline cache's data to save, where there is one.
    pub fn pipeline_cache_data(&self) -> Option<Vec<u8>> {
        self.pipeline_cache.as_ref()?.get_data()
    }
}

impl WgpuBackend {
    /// Waits for the GPU to finish the offscreen frame before the last one
    /// ended, so no more than two are in flight, as a window's swap chain
    /// keeps them: a headless run's frame time is then the CPU's or the
    /// GPU's, whichever is slower, and its frames don't pile up.
    pub fn wait_for_frame_before_last(&self) -> Result<(), BackendError> {
        // With the last frame still on its way, `submitted` is a frame
        // behind.
        let before = usize::from(self.submitter.pending());
        if let Some(index) = self.submitted[before].clone() {
            self.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(index),
                    timeout: None,
                })
                .map_err(device_error)?;
        }
        Ok(())
    }

    /// The GPU time of each frame stage summed since last taken
    /// ([`timer::STAGES`]); `None` where the device has no timestamps.
    pub fn take_gpu_times(&self) -> Option<timer::GpuTimes> {
        self.timer.as_ref().map(timer::GpuTimer::take)
    }

    /// The GPU's milliseconds in each stage of the newest frame read back,
    /// and how many frames ago that was.
    pub fn last_gpu_times(&self) -> Option<([f64; timer::STAGES.len()], u64)> {
        self.timer.as_ref().and_then(timer::GpuTimer::last)
    }

    /// What each pass drew, summed over the frames since last taken.
    pub fn take_draw_work(&self) -> work::DrawWork {
        let (all, last) = self.work.get();
        self.work.set((work::DrawWork::default(), last));
        all
    }

    /// What each pass of the last frame drew.
    pub fn last_draw_work(&self) -> work::DrawWork {
        self.work.get().1
    }

    /// The time spent waiting at the ends of the frames since last taken.
    pub fn take_waits(&mut self) -> work::Waits {
        std::mem::take(&mut self.waits)
    }

    /// Ends the frame as [`RenderBackend::end_frame`] does, letting
    /// `overlay` draw over the world first.
    pub fn end_frame_with(
        &mut self,
        overlay: &mut dyn FnMut(OverlayTarget<'_>),
    ) -> Result<(), BackendError> {
        self.finish_frame(Some(overlay))
    }

    /// Waits for the frame on its way, notes its submission and makes the
    /// writes held while it went.
    fn land(&mut self) {
        if let Some(index) = self.submitter.take() {
            self.submitted = [self.submitted[1].take(), Some(index)];
            if let Some(t) = &self.timer {
                t.after_submit(&self.device);
            }
        }
        self.submitter.release();
    }

    /// Puts the water before the first fading draw, if any: a fading one's
    /// depth would else keep the water behind it out, and its bed show
    /// through. The 360 draws its water before all that fades (phase 2,
    /// 0x821D7078, against 5, 0x8256AF40). The queue sorts it last, as the
    /// nearest thing; the rest keep their order.
    fn water_before_fading(&self, draws: &mut [RecordedDraw]) {
        let Some(first) = draws.iter().position(RecordedDraw::fades) else {
            return;
        };
        draws[first..].sort_by_key(|d| !self.is_water(d));
    }

    fn finish_frame(
        &mut self,
        mut overlay: Option<&mut dyn FnMut(OverlayTarget<'_>)>,
    ) -> Result<(), BackendError> {
        let OpenFrame {
            view,
            frustum: _,
            mut draws,
            uniforms,
            slots,
            palette,
            blobs,
        } = self
            .frame
            .take()
            .ok_or(BackendError::NotInFrame("end_frame"))?;
        self.water_before_fading(&mut draws);
        let waited = std::time::Instant::now();
        self.land();
        self.waits.submit += waited.elapsed();
        // Counted even if the frame is skipped below, so palettes set for it
        // are never accepted by the next.
        self.frames += 1;
        // A draw is encoded at most once a shadow cascade, and in the depth,
        // world and glow passes; a fading one twice in the last two and not
        // in the first.
        if let Some(indirect) = &mut self.indirect {
            indirect.args.get_mut().clear();
            let most = draws.len() as u64 * (shadow::CASCADES as u64 + 4);
            if most * batch::ARGS_SIZE > indirect.buffer.size() {
                *indirect = batch::Indirect::new(&self.device, most.next_power_of_two());
            }
        }
        let blobs = blob::showing(&blobs, &view);
        self.blobs.reserve(&self.device, blobs.len());
        let mut regroup = false;
        if uniforms.len() as u64 > self.draw_buffer.size() {
            let draws = (uniforms.len() as u64 / DRAW_UNIFORM_SIZE).next_power_of_two();
            self.draw_buffer = Self::draw_uniforms(&self.device, draws);
            regroup = true;
        }
        if slots.len() as u64 * SLOT_SIZE > self.slot_buffer.size() {
            self.slot_buffer = Self::slots(&self.device, (slots.len() as u64).next_power_of_two());
            regroup = true;
        }
        if palette.len() as u64 * 64 > self.palette_buffer.size() {
            self.palette_buffer =
                Self::palette(&self.device, (palette.len() as u64).next_power_of_two());
            regroup = true;
        }
        if regroup {
            self.draw_group = Self::draw_group(
                &self.device,
                &self.draw_layout,
                &self.draw_buffer,
                &self.palette_buffer,
                &self.slot_buffer,
            );
        }
        if !uniforms.is_empty() {
            self.submitter.write_buffer(&self.draw_buffer, 0, &uniforms);
            self.submitter
                .write_buffer(&self.slot_buffer, 0, bytemuck::cast_slice(&slots));
        }
        if !palette.is_empty() {
            self.submitter
                .write_buffer(&self.palette_buffer, 0, bytemuck::cast_slice(&palette));
        }
        if self.texture_slots.changed {
            self.texture_slots.changed = false;
            self.maps_group = Self::maps_group(
                &self.device,
                &self.maps_layout,
                &self.texture_slots.views(),
                if self.earlier_sampling {
                    &self.earlier_samplers
                } else {
                    &self.samplers
                },
            );
        }
        let size = self.size();
        let format = self.overlay_format();
        let over = |target: &wgpu::TextureView,
                    overlay: &mut Option<&mut dyn FnMut(OverlayTarget<'_>)>| {
            overlay.as_mut().map(|f| {
                let mut encoder = self.device.create_command_encoder(&Default::default());
                f(OverlayTarget {
                    device: &self.device,
                    queue: &self.queue,
                    encoder: &mut encoder,
                    view: target,
                    format,
                    size,
                });
                encoder.finish()
            })
        };
        match &self.target {
            Target::Offscreen { texture, .. } => {
                let target = texture.create_view(&Default::default());
                let commands = self.encode(&view, &draws, &blobs, &target)?;
                write_arguments(&mut self.submitter, self.indirect.as_ref());
                let gamma = overlay_view(texture, format);
                let overlay = over(&gamma, &mut overlay);
                self.submitter.send(commands, overlay, None);
            }
            // In the background: nothing to draw to.
            Target::Window { surface: None, .. } => {}
            Target::Window {
                surface: Some(surface),
                config,
                ..
            } => {
                let waited = std::time::Instant::now();
                let given = surface.get_current_texture();
                self.waits.window += waited.elapsed();
                let frame = match given {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    other => match on_missed_frame(&other) {
                        Missed::Reconfigure => {
                            surface.configure(&self.device, config);
                            return Ok(());
                        }
                        Missed::Skip => return Ok(()),
                        Missed::Fail => return Err(BackendError::Device(format!("{other:?}"))),
                    },
                };
                let target = frame.texture.create_view(&Default::default());
                let commands = self.encode(&view, &draws, &blobs, &target)?;
                write_arguments(&mut self.submitter, self.indirect.as_ref());
                let gamma = overlay_view(&frame.texture, format);
                let overlay = over(&gamma, &mut overlay);
                if self.capture_wanted {
                    // Read back before it is presented, so all of it here.
                    self.capture_wanted = false;
                    let index = self
                        .queue
                        .submit(std::iter::once(commands.finish()).chain(overlay));
                    self.submitted = [self.submitted[1].take(), Some(index)];
                    let (w, h) = (frame.texture.width(), frame.texture.height());
                    let mut px = read_texture(&self.device, &self.queue, &frame.texture, w, h)?;
                    if matches!(
                        config.format.remove_srgb_suffix(),
                        wgpu::TextureFormat::Bgra8Unorm
                    ) {
                        px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                    }
                    self.captured = Some((w, h, px));
                    self.queue.present(frame);
                    if let Some(t) = &self.timer {
                        t.after_submit(&self.device);
                    }
                } else {
                    self.submitter.send(commands, overlay, Some(frame));
                }
            }
        }
        self.keep_spare(draws, uniforms, slots, palette);
        Ok(())
    }

    /// Keeps a finished frame's lists, emptied, for the next frame.
    fn keep_spare(
        &mut self,
        mut draws: Vec<RecordedDraw>,
        mut uniforms: Vec<u8>,
        mut slots: Vec<[u32; 2]>,
        mut palette: Vec<[f32; 16]>,
    ) {
        draws.clear();
        uniforms.clear();
        slots.clear();
        palette.clear();
        self.spare = Some((draws, uniforms, slots, palette));
    }
}

/// Copies `texture` (4 bytes a texel, `width` x `height`) back to the CPU,
/// rows top down, waiting for the GPU.
fn read_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, BackendError> {
    let row = width * 4;
    let padded_row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded_row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(device_error)?;
    rx.recv().map_err(device_error)?.map_err(device_error)?;
    let mapped = buffer.get_mapped_range(..).map_err(device_error)?;
    let mut out = Vec::with_capacity((row * height) as usize);
    for y in 0..height {
        let start = (y * padded_row) as usize;
        out.extend_from_slice(&mapped[start..start + row as usize]);
    }
    Ok(out)
}

/// What the materials' texture array needs of the device
/// ([`TextureSlots`]): every D3D12 and Vulkan desktop GPU this runs on has
/// it (checked on the Quadro P2000 under both and on WARP).
fn maps_features() -> wgpu::Features {
    wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
}

/// The records a uniform binding of the material table holds: as many as
/// fit the 64 KiB a binding may be, in a multiple of 8 so each window
/// starts at a multiple of 256 bytes.
const MATERIAL_WINDOW: u32 = 184;

/// The bytes of group 4's binding.
fn material_binding_size(table: bool) -> u64 {
    let size = std::mem::size_of::<MaterialUniforms>() as u64;
    if table {
        size * u64::from(MATERIAL_WINDOW)
    } else {
        size
    }
}

/// What binding a window of material records at once needs: a draw's place in
/// the table is read from the draws' buffer, so the shader can't show it
/// uniform when it indexes the maps.
fn material_table_features() -> wgpu::Features {
    wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
}

/// Whether the material table is used on a device with `features`;
/// `M2_MATERIALS=bound` binds each material in turn, to compare.
fn material_table(features: wgpu::Features) -> bool {
    features.contains(material_table_features())
        && !std::env::var("M2_MATERIALS").is_ok_and(|v| v == "bound")
}

/// Whether draws of `blend` have a pipeline in the glow layer
/// (`encode_glows`): glows add themselves, translucent surfaces cover, and
/// what is part faded away both covers and adds its colour.
fn in_glow_layer(blend: BlendKind) -> bool {
    matches!(
        blend,
        BlendKind::Additive | BlendKind::Translucent | BlendKind::Fading
    )
}

/// What a frame does when the window gives it no picture to draw to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missed {
    /// Configure the surface again and skip the frame.
    Reconfigure,
    /// Skip the frame and try the next.
    Skip,
    /// Stop with an error.
    Fail,
}

/// [`Missed`] for a picture the surface didn't give. A disconnected
/// remote session (the display swapped for a 640x480 stand-in) makes the
/// acquire fail as `Validation`; that is treated like a lost surface, so a
/// long unattended run carries on and draws again once the display is
/// back, rather than ending the game.
fn on_missed_frame(status: &wgpu::CurrentSurfaceTexture) -> Missed {
    match status {
        wgpu::CurrentSurfaceTexture::Outdated
        | wgpu::CurrentSurfaceTexture::Lost
        | wgpu::CurrentSurfaceTexture::Validation => Missed::Reconfigure,
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
            Missed::Skip
        }
        _ => Missed::Fail,
    }
}

/// A view of `texture` in `format` (its own, or its non-sRGB twin for an
/// overlay).
fn overlay_view(texture: &wgpu::Texture, format: wgpu::TextureFormat) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(format),
        ..Default::default()
    })
}

/// Whether `M2_SKIP_DRAWS` names this kind of draw.
fn skipped(blend: BlendKind) -> bool {
    static SKIP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let skip = SKIP.get_or_init(|| std::env::var("M2_SKIP_DRAWS").unwrap_or_default());
    let name = match blend {
        BlendKind::Opaque => "opaque",
        BlendKind::Masked => "masked",
        BlendKind::Translucent => "translucent",
        BlendKind::Additive => "additive",
        BlendKind::Fading => "fading",
    };
    skip.split(',').any(|s| s.trim() == name)
}

/// The number an environment switch holds, if set.
fn env_f32(name: &str) -> Option<f32> {
    std::env::var(name).ok().and_then(|v| v.parse::<f32>().ok())
}

#[cfg(test)]
mod missed_frame_tests {
    use super::*;

    #[test]
    fn a_frame_the_window_did_not_give_is_retried_not_fatal() {
        use wgpu::CurrentSurfaceTexture as S;
        assert_eq!(on_missed_frame(&S::Validation), Missed::Reconfigure);
        assert_eq!(on_missed_frame(&S::Lost), Missed::Reconfigure);
        assert_eq!(on_missed_frame(&S::Outdated), Missed::Reconfigure);
        assert_eq!(on_missed_frame(&S::Timeout), Missed::Skip);
        assert_eq!(on_missed_frame(&S::Occluded), Missed::Skip);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::buffer::{VertexFormat, VertexSemantic};

    fn layout(attributes: &[(VertexSemantic, VertexFormat)]) -> VertexLayout {
        VertexLayout::packed(attributes).expect("valid layout")
    }

    #[test]
    fn equal_layouts_share_a_number_and_different_ones_do_not() {
        let a = layout(&[(VertexSemantic::Position, VertexFormat::Float3)]);
        let b = layout(&[
            (VertexSemantic::Position, VertexFormat::Float3),
            (VertexSemantic::TexCoord(0), VertexFormat::Float2),
        ]);
        let mut layouts = Layouts::default();
        let ia = layouts.id(&a);
        let ib = layouts.id(&b);
        assert_ne!(ia, ib);
        assert_eq!(layouts.id(&a.clone()), ia);
        assert_eq!(layouts.id(&b), ib);
        assert_eq!(layouts.get(ia), &a);
        assert_eq!(layouts.get(ib), &b);
        assert_eq!(layouts.all.len(), 2);
    }

    #[test]
    fn only_glows_and_what_is_seen_through_draw_in_the_glow_layer() {
        assert!(in_glow_layer(BlendKind::Additive));
        assert!(in_glow_layer(BlendKind::Translucent));
        assert!(in_glow_layer(BlendKind::Fading));
        assert!(!in_glow_layer(BlendKind::Opaque));
        assert!(!in_glow_layer(BlendKind::Masked));
    }
}

#[cfg(test)]
mod material_slot_tests {
    use super::*;
    use crate::buffer::RawHandle;

    fn texture(index: u32) -> TextureHandle {
        TextureHandle(RawHandle {
            index,
            generation: 0,
        })
    }

    #[test]
    fn a_map_holds_one_place_while_any_material_uses_it() {
        let mut slots = TextureSlots::new("white", MAX_TEXTURES);
        assert_eq!(slots.acquire(None, || "never"), 0);
        let a = slots.acquire(Some(texture(5)), || "a");
        assert_eq!(slots.acquire(Some(texture(5)), || "again"), a);
        let b = slots.acquire(Some(texture(6)), || "b");
        assert_ne!(a, b);
        assert_eq!(slots.views(), [&"white", &"a", &"b"]);
        slots.changed = false;
        slots.release(a);
        assert_eq!(slots.views()[a as usize], &"a", "still held once");
        slots.release(a);
        assert_eq!(slots.views()[a as usize], &"white", "freed");
        // Freeing needs no new array; a new map in the freed place does.
        assert!(!slots.changed);
        assert_eq!(slots.acquire(Some(texture(7)), || "c"), a);
        assert!(slots.changed);
        // The stand-in is never let go.
        slots.release(0);
        assert_eq!(slots.views()[0], &"white");
    }

    #[test]
    fn the_texture_array_fits_the_gpu() {
        // A desktop GPU takes the whole array; a phone's lower limit (it
        // counts the samplers too) shortens it.
        assert_eq!(texture_capacity(u32::MAX), MAX_TEXTURES);
        assert_eq!(
            texture_capacity(MAX_TEXTURES + SAMPLERS as u32),
            MAX_TEXTURES
        );
        assert_eq!(
            texture_capacity(MAX_TEXTURES),
            MAX_TEXTURES - SAMPLERS as u32
        );
        assert_eq!(texture_capacity(4096), 4096 - SAMPLERS as u32);
        assert_eq!(texture_capacity(0), 1);
        // A full short array draws the stand-in.
        let mut slots = TextureSlots::new("white", 2);
        assert_eq!(slots.acquire(Some(texture(1)), || "a"), 1);
        assert_eq!(slots.acquire(Some(texture(2)), || "b"), 0);
    }

    #[test]
    fn the_texture_header_flags_pick_the_sampler() {
        let index = |texture_flags, clamp| {
            sampler_index(&MaterialDesc {
                texture_flags,
                clamp,
                ..MaterialDesc::default()
            })
        };
        // 0x82203958: linear by default, u and v clamped by 0x02 and 0x04.
        assert_eq!(index(0x00, false), 0);
        assert_eq!(index(0x20, false), 0);
        assert_eq!(index(0x02, false), 1);
        assert_eq!(index(0x06, false), 3);
        assert_eq!(index(0x0e, false), 3);
        assert_eq!(index(0x00, true), 3);
        // 0x40 the nearest mip, 0x01 point with no mips (over 0x40),
        // 0x80 no mips.
        assert_eq!(index(0x40, false), 4);
        assert_eq!(index(0x47, false), 11);
        assert_eq!(index(0x80, false), 12);
        assert!((0..=0xff).all(|f| (index(f, false) as usize) < SAMPLERS));
        // The layout holds every sampler the bind group is given.
        let [_, samplers] = maps_layout_entries(MAX_TEXTURES);
        assert_eq!(samplers.count.map(|n| n.get() as usize), Some(SAMPLERS));
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    #[test]
    fn ranges_are_taken_aligned_and_merge_when_given_back() {
        let mut f = FreeRanges::new(1000);
        assert_eq!(f.take(100, 4), Some(0));
        // Aligned to a 52-byte stride: 100 rounds up to 104.
        assert_eq!(f.take(52, 52), Some(104));
        // The 4 bytes the alignment skipped are still free.
        assert_eq!(f.take(10, 4), Some(156));
        assert_eq!(f.take(4, 4), Some(100));
        assert_eq!(f.take(2000, 4), None);
        f.give(0, 100);
        f.give(104, 52);
        f.give(156, 10);
        assert!(!f.is_empty());
        f.give(100, 4);
        assert!(f.is_empty(), "{:?}", f.free);
    }

    #[test]
    fn a_freed_hole_is_filled_first() {
        let mut f = FreeRanges::new(1000);
        let a = f.take(200, 4).unwrap();
        let _b = f.take(200, 4).unwrap();
        f.give(a, 200);
        assert_eq!(f.take(120, 4), Some(0));
        assert_eq!(f.take(80, 4), Some(120));
        assert_eq!(f.take(40, 4), Some(400));
    }

    #[test]
    fn strides_align_to_whole_vertices_and_words() {
        assert_eq!(lcm(52, 4), 52);
        assert_eq!(lcm(6, 4), 12);
        assert_eq!(lcm(4, 4), 4);
        assert_eq!(index_bytes(IndexFormat::U16), 2);
        assert_eq!(index_bytes(IndexFormat::U32), 4);
    }
}

/// Writes the draw arguments the frame's passes read.
fn write_arguments(submitter: &mut submit::Submitter, indirect: Option<&batch::Indirect>) {
    if let Some(indirect) = indirect {
        let args = indirect.args.borrow();
        if !args.is_empty() {
            submitter.write_buffer(&indirect.buffer, 0, bytemuck::cast_slice(&args));
        }
    }
}

/// Whether a frame lays the opaque surfaces' depth first (`encode_depth`).
///
/// The pre-pass shades each pixel once, which pays where the GPU is the
/// limit (the P2000 at 1440p, 9 of 15 ms in fragment shading) and costs
/// where the CPU is: every opaque draw is recorded and validated twice
/// (the 4080 at 720p: 131 fps without, 117 with, the GPU's time lower
/// too). The picture is the same either way (the world pass draws where
/// its depth equals the depth laid, which is what the depth test kept),
/// so by default the choice follows what the timer sees: the GPU's
/// average frame time against the average time between frames. It
/// switches off when the GPU is under 60% of it and back on over 85%,
/// the band between keeping it from flapping. `M2_PREPASS=on` or `off`
/// forces it.
#[derive(Debug)]
struct Prepass {
    forced: Option<bool>,
    on: std::cell::Cell<bool>,
    /// When the last frame began encoding, and the running average of
    /// the time between frames (ms).
    last: std::cell::Cell<Option<std::time::Instant>>,
    interval: std::cell::Cell<f32>,
}

impl Prepass {
    fn new() -> Self {
        Self {
            forced: match std::env::var("M2_PREPASS").as_deref() {
                Ok("off") => Some(false),
                Ok("on") => Some(true),
                _ => None,
            },
            on: std::cell::Cell::new(true),
            last: std::cell::Cell::new(None),
            interval: std::cell::Cell::new(0.0),
        }
    }

    /// Whether this frame lays depth first; `gpu_ms` is the timer's
    /// average GPU frame time (0 when there is none yet).
    fn decide(&self, now: std::time::Instant, gpu_ms: f32) -> bool {
        if let Some(forced) = self.forced {
            return forced;
        }
        if let Some(last) = self.last.replace(Some(now)) {
            // A pause (a menu, a loading screen) isn't a frame time.
            let ms = ((now - last).as_secs_f32() * 1000.0).min(100.0);
            let avg = self.interval.get();
            self.interval.set(if avg > 0.0 {
                avg * 0.95 + ms * 0.05
            } else {
                ms
            });
        }
        let interval = self.interval.get();
        if gpu_ms > 0.0 && interval > 0.0 {
            let share = gpu_ms / interval;
            if self.on.get() && share < 0.6 {
                self.on.set(false);
            } else if !self.on.get() && share > 0.85 {
                self.on.set(true);
            }
        }
        self.on.get()
    }

    /// The decision of the frame being encoded.
    fn now(&self) -> bool {
        self.forced.unwrap_or_else(|| self.on.get())
    }
}

#[cfg(test)]
mod prepass_tests {
    use super::Prepass;
    use std::time::{Duration, Instant};

    /// Runs `frames` frames `ms` apart with the GPU taking `gpu_ms`.
    fn run(p: &Prepass, start: Instant, frames: u32, ms: u64, gpu_ms: f32) -> bool {
        let mut on = p.on.get();
        for i in 0..frames {
            on = p.decide(start + Duration::from_millis(ms * u64::from(i)), gpu_ms);
        }
        on
    }

    #[test]
    fn follows_the_gpu_share_with_a_band() {
        let p = Prepass::new();
        if p.forced.is_some() {
            return;
        }
        let t = Instant::now();
        // Starts on, with no timer data it stays on.
        assert!(run(&p, t, 10, 8, 0.0));
        // The GPU idle most of a frame: off.
        assert!(!run(&p, t, 200, 8, 1.0));
        // In the band (70%): stays off.
        assert!(!run(&p, t, 200, 8, 5.6));
        // The GPU the limit (95%): back on.
        assert!(run(&p, t, 200, 8, 7.6));
        // In the band again: stays on.
        assert!(run(&p, t, 200, 8, 5.6));
    }

    #[test]
    fn a_pause_is_not_a_frame_time() {
        let p = Prepass::new();
        if p.forced.is_some() {
            return;
        }
        let t = Instant::now();
        run(&p, t, 50, 8, 7.0);
        // One long stall (a loading screen) moves the average by 100 ms
        // at most, a twentieth of it.
        p.decide(t + Duration::from_secs(60), 7.0);
        assert!(p.interval.get() < 15.0, "{}", p.interval.get());
    }
}
