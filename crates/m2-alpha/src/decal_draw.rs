//! Draws the decals ([`m2_engine::decals`]): every cut decal's triangles
//! in one dynamic buffer through the [`RenderBackend`], a draw for each
//! run of one texture (the decal table's, [`m2_engine::decals::DecalTable`]),
//! blended, biased towards the camera so they sit on the surfaces they
//! were cut from.
//!
//! From the 360 code: the decals' vertex buffer is 0x25800 bytes of
//! 28-byte vertices (`Decals_Init` 0x821E6958), re-filled from both lists
//! every frame (`Decals_FrameReset` 0x821E7A30). Inferred: the decals
//! drawn unlit.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use m2_engine::AssetSource;
use m2_engine::decals::{Decal, Decals};
use m2_engine::model::{MaterialCache, upload_texture};
use m2_math::glam::{Mat4, Vec3};
use m2_render::{
    BlendMode, BufferUsage, DrawCall, DrawQueue, Geometry, Layer, MaterialDesc, MaterialId,
    Primitive, RenderBackend, Topology, VertexBufferDesc, VertexBufferHandle, VertexFormat,
    VertexLayout, VertexSemantic,
};

/// Vertices the buffer holds: the 360's 0x25800 bytes of 28-byte
/// vertices.
pub const CAPACITY: usize = 0x25800 / 28;
/// Floats a vertex: place, texture position, colour.
const VERTEX: usize = 3 + 2 + 4;
/// The game's generic bullet mark and large mark textures (name hashes:
/// `global_decal_generic_bullet_01`, `global_decal_generic_super_01`):
/// the marks where the decal tables did not load.
pub const SMALL_TEXTURE: u32 = 0xe7d8_f9df;
pub const LARGE_TEXTURE: u32 = 0x155b_0f9e;

#[derive(Debug)]
pub struct DecalDraw {
    vb: VertexBufferHandle,
    /// A material for each texture loaded.
    materials: HashMap<u32, MaterialId>,
    vertices: Vec<f32>,
    /// Vertices drawn last frame, for the log.
    pub drawn: usize,
}

impl DecalDraw {
    /// Uploads `textures` (the decal table's, and the two fallbacks) and
    /// makes the buffer. A texture that won't load is left out: its
    /// decals aren't drawn.
    pub fn load(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
        textures: &[u32],
    ) -> anyhow::Result<Self> {
        let mut loaded = HashMap::new();
        for &hash in textures.iter().chain(&[SMALL_TEXTURE, LARGE_TEXTURE]) {
            if hash == 0 || loaded.contains_key(&hash) {
                continue;
            }
            let Ok(texture) = source.texture(hash, 512) else {
                eprintln!("decals: texture {hash:08x} not loaded");
                continue;
            };
            let (texture, _) = upload_texture(backend, &texture)?;
            let id = materials.define(
                backend,
                &MaterialDesc {
                    texture: Some(texture),
                    color: [1.0; 4],
                    blend: BlendMode::Translucent,
                    double_sided: false,
                    lit: false,
                    vertex_color: true,
                    fog: true,
                    clamp: true,
                    depth_bias: true,
                    ..MaterialDesc::default()
                },
            )?;
            loaded.insert(hash, id);
        }
        eprintln!("decals: {} textures", loaded.len());
        use VertexFormat::*;
        use VertexSemantic::*;
        let layout =
            VertexLayout::packed(&[(Position, Float3), (TexCoord(0), Float2), (Color, Float4)])?;
        let vb = backend.create_vertex_buffer(
            &VertexBufferDesc {
                layout,
                vertex_count: CAPACITY as u32,
                usage: BufferUsage::Dynamic,
            },
            None,
        )?;
        Ok(Self {
            vb,
            materials: loaded,
            vertices: Vec::new(),
            drawn: 0,
        })
    }

    /// Fills the buffer from both lists and queues a draw for each run of
    /// one texture.
    pub fn draw(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        decals: &Decals,
    ) -> anyhow::Result<()> {
        self.vertices.clear();
        let materials = &self.materials;
        let mut shown: Vec<&Decal> = decals
            .small
            .iter()
            .rev()
            .chain(decals.large.iter().rev())
            .filter(|d| materials.contains_key(&d.texture))
            .collect();
        let runs = fill(&mut self.vertices, &mut shown);
        self.drawn = runs.last().map_or(0, |r| r.1 + r.2);
        if self.drawn == 0 {
            return Ok(());
        }
        let bytes: Vec<u8> = self.vertices.iter().flat_map(|f| f.to_le_bytes()).collect();
        backend.write_vertex_buffer(self.vb, 0, &bytes)?;
        for (texture, first, count, origin) in runs {
            let Some(&material) = self.materials.get(&texture) else {
                continue;
            };
            queue.push(Primitive {
                call: DrawCall {
                    material,
                    topology: Topology::TriangleList,
                    vertex_buffer: self.vb,
                    geometry: Geometry::Vertices {
                        first: first as u32,
                        count: count as u32,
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
                sort_origin: origin,
                user: 0,
            });
        }
        Ok(())
    }
}

/// Writes the decals of `shown` (newest first; those past the buffer
/// left out) grouped by texture: each run's texture, first vertex, count
/// and a point of it.
fn fill(out: &mut Vec<f32>, shown: &mut Vec<&Decal>) -> Vec<(u32, usize, usize, Vec3)> {
    let mut n = 0;
    shown.retain(|d| {
        let fits = n + d.vertices.len() <= CAPACITY;
        if fits {
            n += d.vertices.len();
        }
        fits
    });
    shown.sort_by_key(|d| d.texture);
    let mut runs: Vec<(u32, usize, usize, Vec3)> = Vec::new();
    let mut at = 0;
    for d in shown.iter() {
        let a = d.alpha();
        for v in &d.vertices {
            out.extend_from_slice(&[v.at.x, v.at.y, v.at.z, v.uv[0], v.uv[1], 1.0, 1.0, 1.0, a]);
        }
        match runs.last_mut() {
            Some(r) if r.0 == d.texture => r.2 += d.vertices.len(),
            _ => runs.push((
                d.texture,
                at,
                d.vertices.len(),
                d.vertices.first().map_or(Vec3::ZERO, |v| v.at),
            )),
        }
        at += d.vertices.len();
    }
    debug_assert_eq!(out.len(), at * VERTEX);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::decals::DecalVertex;

    #[test]
    fn the_buffer_is_the_360s_and_keeps_the_newest_by_texture() {
        assert_eq!(CAPACITY, 5485);
        let decal = |n: usize, texture: u32, a: f32| Decal {
            on: None,
            texture,
            vertices: vec![
                DecalVertex {
                    at: Vec3::ZERO,
                    uv: [0.0; 2]
                };
                n
            ],
            strength: a,
            fade: None,
        };
        let (newest, middle, oldest) = (decal(3, 2, 0.9), decal(3, 1, 0.5), decal(5480, 2, 0.1));
        let mut shown = vec![&newest, &middle, &oldest];
        let mut out = Vec::new();
        let runs = fill(&mut out, &mut shown);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert_eq!((runs[0].0, runs[0].1, runs[0].2), (1, 0, 3));
        assert_eq!(
            (runs[1].0, runs[1].1, runs[1].2),
            (2, 3, 3),
            "the oldest doesn't fit"
        );
        assert_eq!(out[3 * VERTEX + 8], 0.9);
    }
}
