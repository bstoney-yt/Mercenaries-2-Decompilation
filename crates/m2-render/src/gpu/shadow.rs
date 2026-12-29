//! Sun shadows: cascaded shadow maps.
//!
//! The game's shaders take a four-cascade shadow map (`worldShadowProj`,
//! four matrices, and `shadowSlices`) and never darken highlights below a
//! quarter. Here the view is cut into four slices by distance; each gets an
//! orthographic map from the sun, fitted to a sphere around the slice and
//! moved in whole texels so it doesn't shimmer as the camera moves. The
//! slice distances are the game's ([`SPLITS`]); the map size (theirs is
//! 1024 across) and the fitting are this renderer's choices.
//!
//! All four maps are drawn again every frame, as the game draws them: its
//! frame's shadow pass (360 code, 0x821B6A98, after `CollectShadowCasters`)
//! runs the casters into each of the four slices in turn, every frame
//! ([`Schedule::Every`]). Keeping the far maps for a few frames
//! ([`Schedule::Staggered`], this renderer's earlier saving) let a turning
//! camera's view run past a kept map's edge, where shadows came and went
//! from one frame to the next.
//!
//! # Provenance
//!
//! Clean-room: standard cascaded shadow mapping, written against glam and
//! wgpu; the cascade count, the quarter-strength highlight rule (the
//! game's shader constants) and redrawing every map each frame (the 360
//! code) are the game's.

use m2_math::glam::{Mat4, Vec3, Vec4};

use crate::backend::View;
use crate::buffer::{VertexFormat, VertexLayout, VertexSemantic};

/// Cascades, as the game's shaders have.
pub const CASCADES: usize = 4;
/// Texels along each side of a cascade's map.
pub const SIZE: u32 = 2048;
/// Where each slice ends past the near plane, as a fraction of the shadow
/// distance. From the 360 code (0x82569110): each slice is three times as
/// long as the one before (3.0 at 0x820C7A20), the first the base distance
/// (10 m unless `Graphics.SetShadowBaseDistance` 0x82318038 says
/// otherwise), so they end 10, 40, 130 and 400 m on.
const SPLITS: [f32; CASCADES] = [0.025, 0.1, 0.325, 1.0];
/// Metres towards the sun beyond a slice's sphere that still cast into it
/// (hills and towers outside the view).
const REACH: f32 = 400.0;
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// How far casters are pushed from the sun in the maps, the only thing that
/// keeps a surface from shading itself. From the 360 code (0x82574A10, which
/// sets each slice's from the tables at 0x82DE8CA8 and 0x82DE8CB8): 2.5
/// times the depth's change over a texel, and 2^-20 of the maps' depth
/// range. Those are the first slice's; the other three entries were not
/// found, so all four use them (**Inferred**).
///
/// The constant counts steps of the largest float in a triangle's depths:
/// 16 of them are 2^-20 from a depth of a half on, where the middle of each
/// slice and all beyond it lies, and half that nearer the sun.
pub const BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: 16,
    slope_scale: 2.5,
    clamp: 0.0,
};

/// One frame's cascades.
#[derive(Clone, Copy, Debug)]
pub struct Cascades {
    /// World to each cascade's clip space (depth 0 towards the sun).
    pub matrices: [Mat4; CASCADES],
    /// Rotation into light space, shared by every cascade.
    light: Mat4,
    /// Per cascade, its light-space box: x and y bounds, then the depth
    /// range along light-space -z.
    boxes: [[f32; 6]; CASCADES],
    /// View depth where each slice ends.
    pub splits: [f32; CASCADES],
    /// Metres per texel in each cascade.
    pub texels: [f32; CASCADES],
}

impl Cascades {
    /// Cascades covering `view` out to `distance` metres from the camera,
    /// for sunlight travelling along `sun` (pointing down). `None` when the
    /// sun is at or below the horizon.
    pub fn new(view: &View, sun: Vec3, distance: f32) -> Option<Self> {
        let dir = sun.try_normalize()?;
        if dir.y > -0.02 || distance <= 0.0 {
            return None;
        }
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let light = Mat4::look_at_rh(Vec3::ZERO, dir, up);
        let view_proj = view.projection * view.view;
        let inverse = view_proj.inverse();
        // Clip-space depth of a point `d` metres in front of the camera.
        let ndc = |d: f32| {
            let p = view.projection * Vec4::new(0.0, 0.0, -d, 1.0);
            p.z / p.w
        };
        let mut out = Self {
            matrices: [Mat4::IDENTITY; CASCADES],
            light,
            boxes: [[0.0; 6]; CASCADES],
            splits: [0.0; CASCADES],
            texels: [0.0; CASCADES],
        };
        let mut start = view.near;
        for (i, split) in SPLITS.iter().enumerate() {
            let end = (view.near + distance * split).max(start + 1.0);
            let mut corners = [Vec3::ZERO; 8];
            for (k, c) in corners.iter_mut().enumerate() {
                let z = ndc(if k < 4 { start } else { end });
                let x = if k & 1 == 0 { -1.0 } else { 1.0 };
                let y = if k & 2 == 0 { -1.0 } else { 1.0 };
                *c = inverse.project_point3(Vec3::new(x, y, z));
            }
            let centre = corners.iter().copied().sum::<Vec3>() / 8.0;
            let radius = corners
                .iter()
                .map(|c| c.distance(centre))
                .fold(0.0, f32::max);
            // A little spare for a cascade kept a few frames while the
            // camera moves, in whole sixteenths of a metre so the texel
            // size stays put.
            let radius = (radius * 1.05 * 16.0).ceil() / 16.0;
            let texel = 2.0 * radius / SIZE as f32;
            let c = light.transform_point3(centre);
            let (x, y) = ((c.x / texel).floor() * texel, (c.y / texel).floor() * texel);
            let near = -c.z - radius - REACH;
            let far = -c.z + radius;
            let b = [x - radius, x + radius, y - radius, y + radius, near, far];
            out.matrices[i] = Mat4::orthographic_rh(b[0], b[1], b[2], b[3], b[4], b[5]) * light;
            out.boxes[i] = b;
            out.splits[i] = end;
            out.texels[i] = texel;
            start = end;
        }
        Some(out)
    }

    /// Takes cascade `i` as `old` drew it (its map is not redrawn).
    pub fn keep(&mut self, old: &Cascades, i: usize) {
        self.matrices[i] = old.matrices[i];
        self.boxes[i] = old.boxes[i];
        self.texels[i] = old.texels[i];
    }

    /// Whether a caster bounded by `sphere` (world space; `None`: no
    /// bounds) is drawn into cascade `i`: whenever its sphere reaches the
    /// cascade, however small it is there. From the 360 code: the frame's
    /// shadow pass (0x821B6A98) gives each caster a cascade mask from its
    /// bounding sphere against the shadow volume and each cascade's planes
    /// alone (0x82568EA0), and draws it into every cascade left in the mask
    /// (0x821B8140). Leaving out casters under two texels of a cascade, as
    /// this renderer did, made small things' shadows go as they moved into
    /// a coarser cascade.
    pub fn casts_into(&self, i: usize, sphere: Option<(Vec3, f32)>) -> bool {
        sphere.is_none_or(|(centre, radius)| self.touches(i, centre, radius))
    }

    /// Whether a world-space sphere can cast into cascade `i`.
    pub fn touches(&self, i: usize, centre: Vec3, radius: f32) -> bool {
        let c = self.light.transform_point3(centre);
        let b = &self.boxes[i];
        c.x + radius >= b[0]
            && c.x - radius <= b[1]
            && c.y + radius >= b[2]
            && c.y - radius <= b[3]
            && -c.z + radius >= b[4]
            && -c.z - radius <= b[5]
    }
}

/// Which cascades are drawn again on a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schedule {
    /// All four, every frame, as the game does (360 code, 0x821B6A98).
    #[default]
    Every,
    /// [`refreshes`]: this renderer's earlier saving, kept to compare.
    Staggered,
    /// [`refreshes_lightly`]: a phone's.
    Light,
}

impl Schedule {
    /// Whether cascade `i` is drawn again on frame `frame`.
    pub fn due(self, i: usize, frame: u64) -> bool {
        match self {
            Self::Every => true,
            Self::Staggered => refreshes(i, frame),
            Self::Light => refreshes_lightly(i, frame),
        }
    }
}

/// Whether cascade `i` is redrawn on frame `frame`: the near two every
/// frame, the third every other frame, the last every fourth (never on the
/// same frame as the third). Invented (a saving): the game redraws all
/// four every frame ([`Schedule::Every`]).
pub fn refreshes(i: usize, frame: u64) -> bool {
    match i {
        0 | 1 => true,
        2 => frame.is_multiple_of(2),
        _ => frame % 4 == 1,
    }
}

/// [`refreshes`] for a phone ([`crate::gpu::WgpuBackend::set_light_shadows`]):
/// the nearest every frame, the second every other, the third every fourth
/// and the last every eighth, each on frames of its own: under two passes
/// a frame for [`refreshes`]' 2.75. Invented, as [`refreshes`] is.
pub fn refreshes_lightly(i: usize, frame: u64) -> bool {
    match i {
        0 => true,
        1 => frame.is_multiple_of(2),
        2 => frame % 4 == 1,
        _ => frame % 8 == 3,
    }
}

/// A bounding sphere (centre, radius) around the positions in `data`, laid
/// out as `layout`; `None` without readable positions.
pub fn bounds(layout: &VertexLayout, data: &[u8]) -> Option<(Vec3, f32)> {
    let e = layout.find(VertexSemantic::Position)?;
    let stride = layout.stride() as usize;
    let at = e.offset as usize;
    let read = |v: &[u8]| -> Option<Vec3> {
        let f = |i: usize| -> Option<f32> {
            match e.format {
                VertexFormat::Float3 | VertexFormat::Float4 => v
                    .get(at + i * 4..at + i * 4 + 4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                VertexFormat::Half4 => v
                    .get(at + i * 2..at + i * 2 + 2)
                    .map(|b| half(u16::from_le_bytes([b[0], b[1]]))),
                _ => None,
            }
        };
        Some(Vec3::new(f(0)?, f(1)?, f(2)?))
    };
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in data.chunks_exact(stride.max(1)) {
        let p = read(v)?;
        if p.is_finite() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    (lo.x <= hi.x).then(|| ((lo + hi) * 0.5, (hi - lo).length() * 0.5))
}

/// An IEEE half-precision float.
fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// The world-space sphere around a local sphere drawn at `world`.
pub fn transformed(world: Mat4, (centre, radius): (Vec3, f32)) -> (Vec3, f32) {
    let scale = world
        .x_axis
        .truncate()
        .length()
        .max(world.y_axis.truncate().length())
        .max(world.z_axis.truncate().length());
    (world.transform_point3(centre), radius * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phones_schedule_draws_under_two_cascades_a_frame_one_far_at_a_time() {
        let passes: usize = (0..8u64)
            .map(|f| (0..CASCADES).filter(|&i| refreshes_lightly(i, f)).count())
            .sum();
        assert_eq!(passes, 15);
        let usual: usize = (0..8u64)
            .map(|f| (0..CASCADES).filter(|&i| refreshes(i, f)).count())
            .sum();
        assert_eq!(usual, 22);
        for f in 0..64u64 {
            let far = (1..CASCADES).filter(|&i| refreshes_lightly(i, f)).count();
            assert!(far <= 1, "frame {f}");
            assert!(refreshes_lightly(0, f));
        }
    }

    // A pebble 300 m off in the farthest cascade, a fraction of a texel
    // there, still casts into it; one beyond every cascade does not.
    #[test]
    fn a_caster_casts_into_every_cascade_it_reaches_however_small() {
        let view = View {
            view: Mat4::look_at_rh(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -1.0), Vec3::Y),
            projection: Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.5, 2000.0),
            near: 0.5,
            ..View::default()
        };
        let c = Cascades::new(&view, Vec3::new(0.3, -1.0, 0.2), 400.0).expect("sun up");
        let pebble = (Vec3::new(0.0, 0.0, -300.0), 0.05);
        let far = CASCADES - 1;
        assert!(pebble.1 < c.texels[far], "under a texel there");
        assert!(c.casts_into(far, Some(pebble)));
        assert!(c.casts_into(far, None));
        assert!(!c.casts_into(far, Some((Vec3::new(0.0, 0.0, 3000.0), 0.05))));
    }

    #[test]
    fn the_game_draws_every_cascade_every_frame() {
        // 0x821B6A98: four slices, each drawn, every frame.
        assert_eq!(Schedule::default(), Schedule::Every);
        for f in 0..16u64 {
            assert!((0..CASCADES).all(|i| Schedule::Every.due(i, f)));
        }
        // The earlier saving skipped some, which the comparison keeps.
        assert!((0..8u64).any(|f| !Schedule::Staggered.due(3, f)));
        assert_eq!(
            (0..8u64)
                .map(|f| Schedule::Light.due(1, f))
                .collect::<Vec<_>>(),
            (0..8u64)
                .map(|f| refreshes_lightly(1, f))
                .collect::<Vec<_>>()
        );
    }

    fn view() -> View {
        View {
            view: Mat4::look_at_rh(
                Vec3::new(0.0, 2.0, 0.0),
                Vec3::new(0.0, 2.0, -10.0),
                Vec3::Y,
            ),
            projection: Mat4::perspective_infinite_reverse_rh(1.0, 16.0 / 9.0, 0.1),
            ..View::default()
        }
    }

    #[test]
    fn cascades_cover_their_slices() {
        // The game's lengths, 10, 30, 90 and 270 m, from the near plane on
        // (0x82569110), at the shadow distance everything is drawn with.
        let distance = crate::Lighting::default().shadow_distance;
        let c = Cascades::new(&view(), Vec3::new(-0.4, -1.0, 0.3), distance).unwrap();
        for (got, want) in c.splits.iter().zip([10.1, 40.1, 130.1, 400.1]) {
            assert!((got - want).abs() < 1e-3, "{:?}", c.splits);
        }
        // A point 5 m ahead lands inside the first map, 50 m ahead in the third.
        for (i, d) in [(0, 5.0), (2, 50.0)] {
            let p = c.matrices[i].project_point3(Vec3::new(0.0, 0.0, -d));
            assert!(
                p.x.abs() < 1.0 && p.y.abs() < 1.0 && (0.0..1.0).contains(&p.z),
                "{p}"
            );
            assert!(c.touches(i, Vec3::new(0.0, 0.0, -d), 0.5));
        }
        assert!(!c.touches(0, Vec3::new(0.0, 0.0, -150.0), 1.0));
        // No sun, no shadows.
        assert!(Cascades::new(&view(), Vec3::new(0.0, 0.5, 1.0), 200.0).is_none());
    }

    /// Every slice goes with the shadow distance, as the original's go with
    /// its base distance (0x82569110): a fifth of one, a fifth of the other.
    #[test]
    fn a_shorter_base_distance_shortens_every_slice() {
        let usual = crate::Lighting::default().shadow_distance;
        let ends = |distance| {
            Cascades::new(&view(), Vec3::new(-0.4, -1.0, 0.3), distance)
                .unwrap()
                .splits
        };
        for (short, long) in ends(usual * 0.2).into_iter().zip(ends(usual)) {
            assert!((short - long * 0.2).abs() < 0.1, "{short} for {long}");
        }
    }

    /// The first entries of the 360's bias tables (0x82DE8CA8, 0x82DE8CB8),
    /// its depths running the other way.
    #[test]
    fn casters_are_pushed_back_as_far_as_the_games() {
        assert_eq!(BIAS.slope_scale, 2.5);
        assert_eq!(BIAS.clamp, 0.0);
        // The slices' middles lie in the far half of their maps' range,
        // where a float's step is 2^-24.
        let c = Cascades::new(&view(), Vec3::new(-0.4, -1.0, 0.3), 200.0).unwrap();
        for (i, d) in [5.0, 20.0, 60.0, 190.0].into_iter().enumerate() {
            let z = c.matrices[i].project_point3(Vec3::new(0.0, 0.0, -d)).z;
            assert!((0.5..1.0).contains(&z), "slice {i}: {z}");
        }
        assert_eq!(BIAS.constant as f32 * 2f32.powi(-24), 2f32.powi(-20));
        // And the maps are drawn with it: the pipeline can't be asked
        // without a graphics card, so its source is. On a card
        // `lit_ground_does_not_shade_itself` sees it at work.
        let source = include_str!("mod.rs");
        let from = source.find("fn ensure_shadow_pipeline").unwrap();
        let pipeline = &source[from..];
        let pipeline = &pipeline[..pipeline.find("\n    }").unwrap()];
        assert!(pipeline.contains("bias: shadow::BIAS,"));
    }

    #[test]
    fn bounds_read_float_and_half_positions() {
        let layout =
            VertexLayout::packed(&[(VertexSemantic::Position, VertexFormat::Float3)]).unwrap();
        let data: Vec<u8> = [[-1.0f32, 0.0, 0.0], [1.0, 2.0, 0.0]]
            .iter()
            .flatten()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let (c, r) = bounds(&layout, &data).unwrap();
        assert_eq!(c, Vec3::new(0.0, 1.0, 0.0));
        assert!((r - 2f32.sqrt()).abs() < 1e-6);
        let layout =
            VertexLayout::packed(&[(VertexSemantic::Position, VertexFormat::Half4)]).unwrap();
        // 2.0, -0.5, 0, 1 in half precision.
        let data: Vec<u8> = [0x4000u16, 0xb800, 0, 0x3c00]
            .iter()
            .flat_map(|h| h.to_le_bytes())
            .collect();
        assert_eq!(
            bounds(&layout, &data).unwrap(),
            (Vec3::new(2.0, -0.5, 0.0), 0.0)
        );
    }
}
