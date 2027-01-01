//! `--dark-patch-check`: whether the frame drawn while she stands has the
//! game's soft dark patch (its `BlobShadow` component,
//! [`m2_engine::blob_shadow`]) under her and under a vehicle, from the
//! installed game's own records and textures, and whether each darkens the
//! picture. One line `dark-patch-check: PASS` or `FAIL ...` at the end.
//!
//! The picture is taken from close by with the patch, without that one
//! patch and with it again, in the same moment of play. How it is measured
//! is this check's own and says nothing of the original's look.

use m2_math::glam::{Mat4, Vec3};

use crate::camera::FlyCamera;
use crate::game::Game;
use crate::player::Intent;
use crate::scene::PatchUnder;
use m2_render::gpu::WgpuBackend;

/// The longest a vehicle is waited for, steps.
const STEPS: u32 = 1200;
/// The frames a new view is given for its lens to settle, and the time
/// between them (it settles in real time).
const SETTLE: u32 = 30;
const BETWEEN: std::time::Duration = std::time::Duration::from_millis(15);
/// A pixel is darker by at least this much of 255, and at least one in this
/// many is.
const DARKER_BY: f32 = 4.0;
const ONE_IN: usize = 2000;

/// What leaving a patch out did to the picture, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    /// Darker in both pictures with the patch than in the one without.
    darker: usize,
    /// Lighter in both: none should be, so it tells how much the picture
    /// changes by itself.
    lighter: usize,
    of: usize,
}

impl Seen {
    /// From RGBA pictures with the patch, without it and with it again.
    fn between(with: &[u8], without: &[u8], again: &[u8]) -> Self {
        let light =
            |p: &[u8]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
        let mut seen = Self::default();
        for ((a, b), c) in with
            .chunks_exact(4)
            .zip(without.chunks_exact(4))
            .zip(again.chunks_exact(4))
        {
            let (a, b, c) = (light(a), light(b), light(c));
            seen.of += 1;
            seen.darker += usize::from(b - a.max(c) >= DARKER_BY);
            seen.lighter += usize::from(a.min(c) - b >= DARKER_BY);
        }
        seen
    }

    /// Whether the patch darkens the picture.
    fn darkens(&self) -> bool {
        self.darker > 0 && self.darker >= self.of / ONE_IN && self.darker >= self.lighter * 10
    }
}

/// The picture from `eye` towards `at` with and without `patch`.
fn look(
    backend: &mut WgpuBackend,
    game: &mut Game,
    lens: (f32, f32),
    (eye, at): (Vec3, Vec3),
    patch: PatchUnder,
) -> anyhow::Result<Seen> {
    let hers = game.focus();
    let (on_foot, camera) = (game.on_foot, game.camera);
    game.on_foot = false;
    game.camera = FlyCamera::looking_at(eye, at);
    let mut shoot = |without: Option<PatchUnder>, frames: u32| -> anyhow::Result<Vec<u8>> {
        game.scene.without_patch = without;
        for _ in 0..frames {
            crate::render_around(backend, game, hers, lens, None, true)?;
            std::thread::sleep(BETWEEN);
        }
        Ok(backend.read_pixels()?)
    };
    let seen = (|| {
        let with = shoot(None, SETTLE)?;
        let without = shoot(Some(patch), 2)?;
        let again = shoot(None, 2)?;
        Ok(Seen::between(&with, &without, &again))
    })();
    game.scene.without_patch = None;
    game.on_foot = on_foot;
    game.camera = camera;
    seen
}

/// The best of four looks, from each side, at the ground under what stands
/// at `at`, `away` metres off: a wall may stand in the way of one.
fn look_round(
    backend: &mut WgpuBackend,
    game: &mut Game,
    lens: (f32, f32),
    (at, away): (Vec3, f32),
    patch: PatchUnder,
) -> anyhow::Result<Seen> {
    let mut best = Seen::default();
    for side in [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z] {
        let eye = at + side * away + Vec3::Y * (away * 0.6);
        let seen = look(backend, game, lens, (eye, at), patch)?;
        if seen.darkens() {
            return Ok(seen);
        }
        if seen.darker >= best.darker {
            best = seen;
        }
    }
    Ok(best)
}

/// Runs the check.
pub fn run(
    backend: &mut WgpuBackend,
    game: &mut Game,
    lens: (f32, f32),
    tick: f32,
) -> anyhow::Result<()> {
    let (mut hers, mut its) = (false, None);
    for i in 0..STEPS {
        game.step(Intent::default(), tick);
        if i % 10 != 0 {
            continue;
        }
        crate::render(backend, game, lens.0, lens.1, None)?;
        let scene = &game.scene;
        let (Some(p), Some(world)) = (&scene.player, &scene.world) else {
            continue;
        };
        let stands = p.character.position;
        hers = scene.dark_patches.contains(&PatchUnder::Her);
        let place = |v: usize| -> Option<Mat4> {
            world.physics.vehicle_transform(scene.vehicles.get(v)?.id?)
        };
        // The nearest vehicle that has one.
        its = scene
            .dark_patches
            .iter()
            .filter_map(|u| match *u {
                PatchUnder::Vehicle(v) => Some((v, place(v)?.w_axis.truncate())),
                _ => None,
            })
            .min_by(|a, b| {
                let far = |at: Vec3| at.distance_squared(stands);
                far(a.1).total_cmp(&far(b.1))
            });
        if hers && its.is_some() {
            break;
        }
    }
    let feet = game.scene.player.as_ref().map(|p| p.character.position);
    let (true, Some(feet), Some((v, at))) = (hers, feet, its) else {
        eprintln!(
            "dark-patch-check: FAIL laid under her: {hers}, under a vehicle: {}, of {} vehicles, {} in the frame",
            its.is_some(),
            game.scene.vehicles.len(),
            game.scene.dark_patches.len()
        );
        return Ok(());
    };
    let vehicle = &game.scene.vehicles[v];
    let (label, (lo, hi)) = (vehicle.spec.label.clone(), vehicle.model.bounds);
    let away = (hi - lo).with_y(0.0).length() * 0.5 + 3.0;
    let under_her = look_round(backend, game, lens, (feet, 3.0), PatchUnder::Her)?;
    let under_it = look_round(backend, game, lens, (at, away), PatchUnder::Vehicle(v))?;
    let passed = under_her.darkens() && under_it.darkens();
    let told = |s: Seen| {
        format!(
            "darkens {} of {} pixels (lightens {})",
            s.darker, s.of, s.lighter
        )
    };
    eprintln!(
        "dark-patch-check: {} the one under her {}; the one under the {label} {}",
        if passed { "PASS" } else { "FAIL" },
        told(under_her),
        told(under_it)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 x 100 pixels of `light`, the first `n` of them `other`.
    fn picture(light: u8, n: usize, other: u8) -> Vec<u8> {
        (0..10_000)
            .flat_map(|i| {
                let l = if i < n { other } else { light };
                [l, l, l, 255]
            })
            .collect()
    }

    /// Passing takes a picture that is darker for the patch: a pass that
    /// draws nothing, a black frame or a lens still settling don't.
    #[test]
    fn only_a_patch_that_darkens_the_picture_passes() {
        let (plain, dark) = (picture(120, 0, 0), picture(120, 200, 80));
        let seen = Seen::between(&dark, &plain, &dark);
        assert_eq!((seen.darker, seen.lighter, seen.of), (200, 0, 10_000));
        assert!(seen.darkens());
        let fails = |a: &[u8], b: &[u8], c: &[u8]| !Seen::between(a, b, c).darkens();
        assert!(fails(&plain, &plain, &plain), "nothing drawn");
        let black = picture(0, 0, 0);
        assert!(fails(&black, &black, &black), "no picture");
        assert!(fails(&[], &[], &[]), "no pixels");
        assert!(fails(&plain, &dark, &plain), "lighter for it");
        // The whole picture growing lighter or darker by itself.
        let (dim, bright) = (picture(100, 0, 0), picture(140, 0, 0));
        assert!(fails(&dim, &plain, &bright) && fails(&bright, &plain, &dim));
        let few = picture(120, 3, 80);
        assert!(fails(&few, &plain, &few), "a speck");
    }
}
