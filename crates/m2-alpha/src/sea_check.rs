//! `--sea-check`: the sea with the game's own foam over a flat bed,
//! offscreen, and what its foam does to what lies under it.

use anyhow::Context;
use m2_engine::model::MaterialCache;
use m2_engine::{Install, stream};
use m2_math::glam::{Mat4, Vec3};
use m2_render::gpu::WgpuBackend;
use m2_render::{
    DrawCall, Geometry, MaterialDesc, MaterialId, RenderBackend, SurfaceOverride, Topology, View,
};

/// The picture's side, pixels.
const SIZE: u32 = 128;
/// A swim camera's height over the water and distance from what it looks
/// at, metres.
const EYE: (f32, f32) = (3.0, 30.0);
/// The most a shelf's edge may show, and the brightness a dark thing
/// under the sea must stay below: the check's own.
const EDGE: f32 = 8.0;
const PALE: f32 = 175.0;

/// The sea and a dark, flat bed under it.
struct Scene {
    backend: WgpuBackend,
    materials: MaterialCache,
    foam: Option<m2_render::TextureHandle>,
    bed: MaterialId,
}

impl Scene {
    /// The mean brightness (0 to 255) of the middle of a picture of the
    /// sea over the bed `down` metres under it.
    fn shoot(&mut self, down: f32) -> anyhow::Result<f32> {
        let b = &mut self.backend;
        let (vb, ib, sea) = stream::sea_plane(b, &mut self.materials, 0.0, self.foam)?;
        let (bed_vb, bed_ib, _) = stream::sea_plane(b, &mut self.materials, -down, None)?;
        let eye = Vec3::new(0.0, EYE.0, -EYE.1);
        let v = View::perspective(eye, (-eye).normalize(), 0.3, 1.0, 0.1, 1000.0);
        let plane = |material, vb, ib| DrawCall {
            material,
            topology: Topology::TriangleList,
            vertex_buffer: vb,
            geometry: Geometry::Indexed {
                buffer: ib,
                first: 0,
                count: 6,
                base_vertex: 0,
            },
            world: Mat4::IDENTITY,
            skin: None,
            instances: None,
            uv_offset: [0.0; 2],
            tint: [1.0; 4],
            beams_lit: false,
            moved: false,
            surface: SurfaceOverride::NONE,
        };
        b.begin_frame(&v)?;
        b.draw(&plane(self.bed, bed_vb, bed_ib))?;
        b.draw(&plane(sea, vb, ib))?;
        b.end_frame()?;
        let rgba = b.read_pixels()?;
        // The middle quarter: a few metres of sea each way.
        let (from, to) = (SIZE * 3 / 8, SIZE * 5 / 8);
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        for y in from..to {
            for x in from..to {
                let i = ((y * SIZE + x) * 4) as usize;
                sum += rgba[i..i + 3].iter().map(|&c| f32::from(c)).sum::<f32>() / 3.0;
                n += 1.0;
            }
        }
        Ok(sum / n)
    }
}

/// Shoots the sea over beds at several depths, seen along the water as by
/// a swim's camera. The game's water shader measures the water along the
/// view, so a thing 40 cm under it is not white with foam (#1517) and a
/// bed 2 m down looks like one 5 m down, with no line where one gives way
/// to the other (#1518).
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut backend = WgpuBackend::headless(SIZE, SIZE)?;
    let mut materials = MaterialCache::default();
    let mut source = install.open_world()?;
    let name = m2_assets::name_hash("global_seafoam01");
    let texture = source.texture(name, 512).context("the sea's foam")?;
    materials.add_texture(&mut backend, name, Some(&texture))?;
    let foam = materials.texture(name).map(|(t, _)| t);
    let bed = materials.define(
        &mut backend,
        &MaterialDesc {
            color: [0.1, 0.1, 0.1, 1.0],
            lit: false,
            double_sided: true,
            ..MaterialDesc::default()
        },
    )?;
    let mut s = Scene {
        backend,
        materials,
        foam,
        bed,
    };
    let (body, shelf, deep) = (s.shoot(0.4)?, s.shoot(2.0)?, s.shoot(5.0)?);
    let mut ok = true;
    for (what, pass) in [
        (
            format!("something 0.4 m under the sea: brightness {body:.0}, under {PALE:.0}"),
            body < PALE,
        ),
        (
            format!(
                "a shelf 2 m down beside 5 m: {shelf:.0} and {deep:.0}, {:.0} apart, under {EDGE:.0}",
                (shelf - deep).abs()
            ),
            (shelf - deep).abs() < EDGE,
        ),
    ] {
        ok &= pass;
        eprintln!("sea-check: {} {what}", if pass { "PASS" } else { "FAIL" });
    }
    eprintln!("sea-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}
