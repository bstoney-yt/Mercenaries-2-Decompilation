//! `--beam-check`: a searchlight's beam against the night sky, offscreen,
//! in the game's own air and with its own lens.

use anyhow::Context;
use m2_assets::layer::{LAYER_TYPE, Layer};
use m2_assets::name_hash;
use m2_engine::Install;
use m2_engine::atmosphere;
use m2_engine::model::{CpuModel, GpuModel, MaterialCache};
use m2_math::glam::{Mat4, Vec3};
use m2_render::gpu::WgpuBackend;
use m2_render::{DrawQueue, RenderBackend, View};

/// The picture's side, pixels, and the frames the lens gets to settle.
const SIZE: usize = 256;
const FRAMES: usize = 40;
/// The region whose air `VzaCon001` puts on its night record for the boat
/// ride past the searchlights.
const REGION: &str = "rgn_atmo_carmonaislandrain";
/// What the beams' cores show in PC footage of that ride, as displayed
/// luminance (0 to 255), and how far off the check lets them be: the
/// check's own.
const FOOTAGE: (f32, f32) = (153.0, 164.0);
const GIVE: f32 = 20.0;

/// Looks at a searchlight's beam tipped up into the sky, from 120 m to its
/// side, and compares its core with footage: it was a flat white wedge at
/// full brightness (#1048).
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let layers: Vec<u32> = {
        let index = source.archive().index();
        let layers = index.assets().iter();
        layers
            .filter(|a| index.type_hash(a) == LAYER_TYPE)
            .map(|a| a.name_hash)
            .collect()
    };
    let night = layers
        .into_iter()
        .find_map(|h| {
            let data = source.asset(h, LAYER_TYPE).ok()?;
            let layer = Layer::parse(&data).ok()?;
            layer.component("AtmosphereBase")?;
            // Its outline does not matter here.
            atmosphere::read_regions(&layer, |_| Some(vec![[0.0; 2]; 3]))
                .into_iter()
                .find(|r| r.name == REGION)?
                .settings
                .into_iter()
                .find(|s| s.0 == name_hash("night"))
        })
        .with_context(|| format!("{REGION}'s night record"))?
        .1;
    let hash = name_hash("global_prop_spotlight");
    let mut cpu = CpuModel::build(hash, &source.model(hash)?.parse()?, 0);
    cpu.decode_textures(&mut source, 1024);
    let mut backend = WgpuBackend::headless(SIZE as u32, SIZE as u32)?;
    let mut materials = MaterialCache::default();
    for (h, t) in &cpu.textures {
        materials.add_texture(&mut backend, *h, t.as_ref())?;
    }
    let lamp = GpuModel::upload(&mut backend, &mut materials, &cpu)?;
    let ahead = Vec3::new(-1.0, 0.1, 0.0).normalize();
    let mut view = View::perspective(Vec3::new(120.0, 10.0, 0.0), ahead, 1.0, 1.0, 0.5, 3000.0);
    night.apply(&mut view.lighting);
    let mut shoot = |lit: bool| -> anyhow::Result<Vec<f32>> {
        for _ in 0..FRAMES {
            let mut queue = DrawQueue::default();
            if lit {
                // The beam runs along the model's -Z: up, 60 degrees.
                let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_3);
                lamp.draw(&mut queue, up);
            }
            backend.begin_frame(&view)?;
            queue.flush(&view, &mut backend)?;
            backend.end_frame()?;
            // The lens settles in real time.
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let luminance =
            |p: &[u8]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
        Ok(backend
            .read_pixels()?
            .chunks_exact(4)
            .map(luminance)
            .collect())
    };
    let (sky, beam) = (shoot(false)?, shoot(true)?);
    // Its core on each row of the upper half, where only the beam shows.
    let cores: Vec<(f32, f32)> = (0..SIZE / 2)
        .filter_map(|y| {
            (y * SIZE..(y + 1) * SIZE)
                .max_by(|&a, &b| (beam[a] - sky[a]).total_cmp(&(beam[b] - sky[b])))
                .map(|i| (beam[i], sky[i]))
        })
        .collect();
    let mean = |f: fn(&(f32, f32)) -> f32| cores.iter().map(f).sum::<f32>() / cores.len() as f32;
    let (core, behind) = (mean(|c| c.0), mean(|c| c.1));
    let pass = core >= FOOTAGE.0 - GIVE && core <= FOOTAGE.1 + GIVE;
    println!(
        "beam-check: RESULT {}: a searchlight's beam by night shows L{core:.0} over a sky of \
         L{behind:.0}; footage shows L{:.0} to L{:.0}",
        if pass { "PASS" } else { "FAIL" },
        FOOTAGE.0,
        FOOTAGE.1,
    );
    Ok(pass)
}
