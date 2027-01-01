//! `--unseen-shadow-check`: whether what stands out of view keeps casting
//! the shadows that fall into it (playtest item 35), in the installed
//! game's own streets. One line `unseen-shadow-check: PASS` or `FAIL ...`
//! at the end.
//!
//! The camera looks round from over where she stands. Each way, in one
//! moment of play, the picture is taken as played, with everything out of
//! view drawn into the shadow maps too, and with only what is seen drawn.
//! Where the second is darker than the first, a shadow is missing. The
//! third tells whether this spot has any to miss. How it is measured is
//! this check's own and says nothing of the original's look.

use m2_math::glam::Vec3;

use crate::camera::FlyCamera;
use crate::game::Game;
use crate::player::Intent;
use crate::scene::Casting;
use m2_render::gpu::WgpuBackend;

/// The ways looked, evenly round.
const WAYS: u32 = 16;
/// How far over her the camera stands, metres.
const OVER: f32 = 4.0;
/// Steps for those round her to settle.
const STEPS: u32 = 60;
/// The frames a new view is given for its lens to settle, and the time
/// between them (it settles in real time).
const SETTLE: u32 = 20;
const BETWEEN: std::time::Duration = std::time::Duration::from_millis(15);
/// A shadow is missing where a pixel is darker by this much of 255 with it,
/// in at least one pixel of this many.
const DARKER_BY: f32 = 6.0;
const ONE_IN: usize = 2000;

/// How many pixels are darker in `whole` than in both `before` and `after`
/// (RGBA), if they are a shadow and not the picture changing by itself.
fn missing(before: &[u8], whole: &[u8], after: &[u8]) -> usize {
    let light =
        |p: &[u8]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
    let (mut darker, mut lighter, mut of) = (0usize, 0usize, 0usize);
    for ((a, b), c) in
        (before.chunks_exact(4).zip(whole.chunks_exact(4))).zip(after.chunks_exact(4))
    {
        let (a, b, c) = (light(a), light(b), light(c));
        of += 1;
        darker += usize::from(a.min(c) - b >= DARKER_BY);
        lighter += usize::from(b - a.max(c) >= DARKER_BY);
    }
    let shadow = darker > 0 && darker >= of / ONE_IN && darker >= lighter * 10;
    if shadow { darker } else { 0 }
}

/// Runs the check.
pub fn run(
    backend: &mut WgpuBackend,
    game: &mut Game,
    lens: (f32, f32),
    tick: f32,
) -> anyhow::Result<()> {
    for _ in 0..STEPS {
        game.step(Intent::default(), tick);
        crate::render(backend, game, lens.0, lens.1, None)?;
    }
    let hers = game.focus();
    let (on_foot, camera) = (game.on_foot, game.camera);
    game.on_foot = false;
    let eye = hers + Vec3::Y * OVER;
    let mut shoot = |to: Vec3, casting: Casting, frames: u32| -> anyhow::Result<Vec<u8>> {
        game.camera = FlyCamera::looking_at(eye, eye + to);
        game.scene.casting = casting;
        for _ in 0..frames {
            crate::render_around(backend, game, hers, lens, None, true)?;
            std::thread::sleep(BETWEEN);
        }
        Ok(backend.read_pixels()?)
    };
    let looked = (0..WAYS)
        .map(|k| {
            let (s, c) = (k as f32 / WAYS as f32 * std::f32::consts::TAU).sin_cos();
            let to = Vec3::new(s, -0.35, c);
            let played = shoot(to, Casting::Played, SETTLE)?;
            let whole = shoot(to, Casting::Everything, 2)?;
            let again = shoot(to, Casting::Played, 2)?;
            let seen = shoot(to, Casting::Seen, 2)?;
            let whole_again = shoot(to, Casting::Everything, 2)?;
            let seen_again = shoot(to, Casting::Seen, 2)?;
            Ok((
                missing(&played, &whole, &again),
                missing(&seen, &whole_again, &seen_again),
            ))
        })
        .collect::<anyhow::Result<Vec<(usize, usize)>>>();
    game.scene.casting = Casting::Played;
    (game.on_foot, game.camera) = (on_foot, camera);
    let looked = looked?;
    let ways = |of: &dyn Fn(&(usize, usize)) -> usize| {
        let ways = looked.iter().filter(|l| of(l) > 0).count();
        (ways, looked.iter().map(of).max().unwrap_or(0))
    };
    let ((lost, most), (could, could_most)) = (ways(&|l| l.0), ways(&|l| l.1));
    eprintln!(
        "unseen-shadow-check: {} shadows missing in {lost} of {WAYS} views (at most {most} pixels); with only what is seen drawn, in {could} (at most {could_most})",
        if verdict(&looked) { "PASS" } else { "FAIL" },
    );
    Ok(())
}

/// Whether no shadow is missing as played, where some would be if only what
/// is seen were drawn (each way's pixels missing, as played and so).
fn verdict(looked: &[(usize, usize)]) -> bool {
    looked.iter().all(|l| l.0 == 0) && looked.iter().any(|l| l.1 > 0)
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

    /// A shadow in the whole picture alone is missing; a speck, a picture
    /// changing by itself or something lighter is none.
    #[test]
    fn a_shadow_only_the_whole_picture_has_is_missing() {
        let (plain, shaded) = (picture(120, 0, 0), picture(120, 200, 80));
        assert_eq!(missing(&plain, &shaded, &plain), 200);
        assert_eq!(missing(&shaded, &shaded, &shaded), 0);
        assert_eq!(missing(&shaded, &plain, &shaded), 0);
        assert_eq!(missing(&plain, &picture(120, 3, 80), &plain), 0);
        let (dim, bright) = (picture(100, 0, 0), picture(140, 0, 0));
        assert_eq!(missing(&dim, &plain, &bright), 0);
        assert_eq!(missing(&[], &[], &[]), 0);
    }

    /// It passes only where there was something to lose.
    #[test]
    fn nothing_to_lose_does_not_pass() {
        assert!(verdict(&[(0, 0), (0, 300)]));
        assert!(!verdict(&[(300, 300), (0, 0)]), "lost as played");
        assert!(!verdict(&[(0, 0), (0, 0)]), "nothing casts in here");
        assert!(!verdict(&[]));
    }
}
