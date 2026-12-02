//! Draws the decals ([`m2_engine::decals`]): every cut decal's triangles
//! in one dynamic buffer through the [`RenderBackend`], the small list's
//! with the game's generic bullet mark and the large list's with its
//! generic large mark, blended, biased towards the camera so they sit on
//! the surfaces they were cut from.
//!
//! From the 360 code: the decals' vertex buffer is 0x25800 bytes of
//! 28-byte vertices (`Decals_Init` 0x821E6958), re-filled from both lists
//! every frame (`Decals_FrameReset` 0x821E7A30). Inferred: which texture
//! each decal shows (the game's decal table is not decoded), and the
//! decals drawn unlit.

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
/// `global_decal_generic_bullet_01`, `global_decal_generic_super_01`).
pub const SMALL_TEXTURE: u32 = 0xe7d8_f9df;
pub const LARGE_TEXTURE: u32 = 0x155b_0f9e;

#[derive(Debug)]
pub struct DecalDraw {
    vb: VertexBufferHandle,
    small: MaterialId,
    large: MaterialId,
    vertices: Vec<f32>,
    /// Vertices drawn last frame, for the log.
    pub drawn: usize,
}

impl DecalDraw {
    /// Uploads the two textures and makes the buffer.
    pub fn load(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
    ) -> anyhow::Result<Self> {
        let mut material = |hash: u32| -> anyhow::Result<MaterialId> {
            let texture = source.texture(hash, 512)?;
            let (texture, _) = upload_texture(backend, &texture)?;
            Ok(materials.define(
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
            )?)
        };
        let small = material(SMALL_TEXTURE)?;
        let large = material(LARGE_TEXTURE)?;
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
            small,
            large,
            vertices: Vec::new(),
            drawn: 0,
        })
    }

    /// Fills the buffer from both lists and queues a draw for each.
    pub fn draw(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        decals: &Decals,
    ) -> anyhow::Result<()> {
        self.vertices.clear();
        let small_end = fill(&mut self.vertices, &decals.small, 0);
        let end = fill(&mut self.vertices, &decals.large, small_end);
        self.drawn = end;
        if end == 0 {
            return Ok(());
        }
        let bytes: Vec<u8> = self.vertices.iter().flat_map(|f| f.to_le_bytes()).collect();
        backend.write_vertex_buffer(self.vb, 0, &bytes)?;
        let near = |list: &[Decal]| {
            list.last()
                .and_then(|d| d.vertices.first())
                .map_or(Vec3::ZERO, |v| v.at)
        };
        for (first, count, material, origin) in [
            (0, small_end, self.small, near(&decals.small)),
            (small_end, end - small_end, self.large, near(&decals.large)),
        ] {
            if count == 0 {
                continue;
            }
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

/// Appends `list`'s vertices (newest kept when the buffer fills), the
/// buffer holding `start` already; the vertex count after.
fn fill(out: &mut Vec<f32>, list: &[Decal], start: usize) -> usize {
    let mut n = start;
    for d in list.iter().rev() {
        if n + d.vertices.len() > CAPACITY {
            break;
        }
        let a = d.alpha();
        for v in &d.vertices {
            out.extend_from_slice(&[v.at.x, v.at.y, v.at.z, v.uv[0], v.uv[1], 1.0, 1.0, 1.0, a]);
        }
        n += d.vertices.len();
    }
    debug_assert_eq!(out.len(), n * VERTEX);
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::decals::DecalVertex;

    #[test]
    fn the_buffer_is_the_360s_and_keeps_the_newest_when_full() {
        assert_eq!(CAPACITY, 5485);
        let decal = |n: usize, a: f32| Decal {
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
        let list = vec![decal(3000, 0.1), decal(3000, 0.9)];
        let mut out = Vec::new();
        let n = fill(&mut out, &list, 0);
        assert_eq!(n, 3000);
        assert_eq!(out[8], 0.9, "the newest drawn");
    }
}
