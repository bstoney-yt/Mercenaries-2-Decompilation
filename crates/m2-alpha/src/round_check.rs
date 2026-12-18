//! `--round-check`: what is seen of guns' rounds on their way, drawn
//! offscreen from the side with the game's own models.

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::model::{CpuModel, GpuModel, MaterialCache};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::gpu::WgpuBackend;
use m2_render::{DrawQueue, RenderBackend, View};

use crate::combat::{Combat, Flying};

/// The picture's width and height, pixels, and how many metres of the
/// round's path it spans.
const SIZE: (u32, u32) = (1200, 100);
const SPAN: f32 = 12.0;
/// How far the round has to go, metres, and the tick, seconds.
const RANGE: f32 = 60.0;
const DT: f32 = 1.0 / 60.0;
/// A pixel this much brighter than the empty picture (0 to 255) is lit.
const LIT: i32 = 24;

/// Shows one round of each of several guns on its way over [`RANGE`]
/// metres, as a shot does, and measures the lit part of the picture: no
/// longer than the round's own model (#1512: it was a solid bar from the
/// gun to what was hit), and nothing for a shotgun's, which has none.
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let hash = {
        let index = source.archive().index();
        index
            .assets()
            .iter()
            .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
            .map(|a| a.name_hash)
            .ok_or_else(|| anyhow::anyhow!("no template database"))?
    };
    let data = source.asset(hash, TEMPLATE_DB_TYPE)?;
    let arms = m2_engine::weapons::read(&Layer::parse(&data)?);
    let mut ok = true;
    for (gun, seen) in [
        ("Carbine", true),
        ("Assault Rifle", true),
        ("Minigun", true),
        ("Shotgun", false),
    ] {
        let Some(spec) = arms.named(gun) else {
            println!("round-check: FAIL no gun named {gun}");
            ok = false;
            continue;
        };
        let mut combat = Combat::default();
        combat.round_seen(&spec.ammo, (Vec3::ZERO, Vec3::X * RANGE), true);
        combat.fly_tracers(DT);
        // Where it is a tick after it leaves the gun.
        let flying: Vec<(u32, Vec3, Vec3)> = combat
            .projectiles()
            .filter_map(|(what, at, v)| match what {
                Flying::Shot(m) => Some((m, at, v)),
                _ => None,
            })
            .collect();
        let Some(&(hash, at, velocity)) = flying.first() else {
            let pass = !seen;
            ok &= pass;
            let word = if pass { "PASS" } else { "FAIL" };
            println!("round-check: {word} {gun}: nothing drawn");
            continue;
        };
        let data = source.model(hash)?;
        let model = data.parse()?;
        let length = model.info.bounds.max[2] - model.info.bounds.min[2];
        let mut cpu = CpuModel::build(hash, &model, 0);
        cpu.decode_textures(&mut source, 256);
        let mut backend = WgpuBackend::headless(SIZE.0, SIZE.1)?;
        let mut materials = MaterialCache::default();
        for (h, t) in &cpu.textures {
            materials.add_texture(&mut backend, *h, t.as_ref())?;
        }
        let mut gpu = GpuModel::upload(&mut backend, &mut materials, &cpu)?;
        gpu.beams_lit = true;
        let turn = Quat::from_rotation_arc(Vec3::Z, velocity.normalize_or(Vec3::Z));
        let mut shoot = |model: Option<&GpuModel>| -> anyhow::Result<Vec<u8>> {
            // From 100 m to the side, nearly flat on.
            let eye = at + Vec3::Z * 100.0;
            let aspect = SIZE.0 as f32 / SIZE.1 as f32;
            let fov = 2.0 * (SPAN / aspect / 200.0).atan();
            let view = View::perspective(eye, Vec3::NEG_Z, fov, aspect, 1.0, 1000.0);
            let mut queue = DrawQueue::default();
            if let Some(m) = model {
                m.draw(&mut queue, Mat4::from_rotation_translation(turn, at));
            }
            backend.begin_frame(&view)?;
            queue.flush(&view, &mut backend)?;
            backend.end_frame()?;
            Ok(backend.read_pixels()?)
        };
        let (empty, full) = (shoot(None)?, shoot(Some(&gpu))?);
        // Each column's most gain over the empty picture.
        let gain = |x: u32| {
            (0..SIZE.1)
                .flat_map(|y| (0..3).map(move |c| ((y * SIZE.0 + x) * 4 + c) as usize))
                .map(|i| i32::from(full[i]) - i32::from(empty[i]))
                .max()
                .unwrap_or(0)
        };
        let lit = (0..SIZE.0).filter(|&x| gain(x) >= LIT).count();
        let lit = lit as f32 * SPAN / SIZE.0 as f32;
        let brightest = (0..SIZE.0).map(gain).max().unwrap_or(0);
        let pass = seen && flying.len() == 1 && lit > 0.2 && lit <= length + 0.1;
        ok &= pass;
        println!(
            "round-check: {} {gun}: {lit:.1} m lit of its {length:.1} m model, \
             {RANGE:.0} m to go, at {:.0} m/s, brightest +{brightest}",
            if pass { "PASS" } else { "FAIL" },
            velocity.length(),
        );
    }
    println!("round-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}
