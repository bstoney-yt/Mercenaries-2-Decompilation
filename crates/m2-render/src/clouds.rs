//! The sky's clouds as the game makes them: the numbers its code hands to
//! its cloud shaders each frame.
//!
//! # The rule
//!
//! From the 360 code and its own shaders (`PgCloudGenFP1`,
//! `PgCloudRenderVP1`, `PgCloudRenderFP1`; set up at 0x821CE450, the mass map
//! drawn at 0x821CEA28 and the clouds at 0x821CEDD0, into a picture of half
//! the size that 0x821CF750 lays over the frame):
//!
//! 1. **The mass map.** Four layers of one tiling noise texture, each a
//!    channel of its own (alpha, red, green, blue) at an offset of its own,
//!    are averaged by the record's `Layer1_Scale`..`Layer4_Scale`: weights,
//!    for all their name. What exceeds 1 - `Coverage`, over `Coverage`, is
//!    turned into a mass by a profile that `Shape` sets. The map is a square
//!    of [`MAP_SIZE`] texels holding a byte each.
//! 2. **Their movement.** `Scroll_U` slides the first layer along the map's
//!    u and `Scroll_V` the second along its v, in repeats a second; the
//!    others stand still ([`Drift`], 0x821CD800). So clouds change shape as
//!    they go.
//! 3. **The deck.** A flat disc that stays with the camera, its underside
//!    half of `Thickness` below [`HEIGHT`]. The map repeats over it every
//!    5,600 m, and it fades out between [`FADE_FROM`] and [`FADE_TO`].
//! 4. **Their thickness.** The mass is a height hanging from the deck's top:
//!    each ray is followed from the underside to the top in eight steps
//!    until it meets the cloud, and takes the mass found there.
//! 5. **Their cover.** `OpacitySrcMin`..`OpacitySrcMax` of mass becomes
//!    `OpacityDstMin`..`OpacityDstMax` of opacity.
//!
//! The shader's side of it is in `gpu::shader`.

use crate::Clouds;

/// The mass map's width and height in texels (0x821CE450).
pub const MAP_SIZE: u32 = 512;
/// The height of the middle of the deck over the camera, metres
/// (0x821CD518, constant at 0x820F8DAC).
pub const HEIGHT: f32 = 750.0;
/// How far off, level, the deck begins to fade and is gone, metres
/// (0x821CD518, constants at 0x820F8DA8 and 0x820F8C88).
pub const FADE_FROM: f32 = 4000.0;
pub const FADE_TO: f32 = 7000.0;
/// Repeats of the map over [`FADE_TO`] metres (constant at 0x820BB644).
const REPEATS: f32 = 1.25;
/// Repeats of the map a metre.
pub const MAP_PER_METRE: f32 = REPEATS / FADE_TO;
/// `Thickness` is held to this, metres (0x821CD6A8, constant at
/// 0x82B7D80C).
const MOST_THICKNESS: f32 = 500.0;
/// The scale on `DarknessK` (0x821CEDD0, constant at 0x820F8BE4).
const DARKNESS_SCALE: f32 = 0.001;
/// The gain standing for the endless one of a record whose `OpacitySrcMin`
/// and `OpacitySrcMax` are the same (some are, both 0): any mass past them
/// is full. Inferred: the game divides by nothing there.
const SHARP: f32 = 1e6;

/// What the shader that makes the mass map takes (`PgCloudGenFP1`'s
/// constants, 0x821CEA28).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "wgpu", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct MapParams {
    /// Each layer's offset on the noise.
    pub offsets: [[f32; 2]; 4],
    /// Each layer's share of the sum: together 1.
    pub weights: [f32; 4],
    /// What the sum must exceed, the scale on what does, and the shares of
    /// the profile's two curves.
    pub cut_scale_shape: [f32; 4],
}

impl Clouds {
    /// Whether there are clouds to draw.
    pub fn any(&self) -> bool {
        self.noise.is_some() && self.coverage > 0.0 && self.weights.iter().sum::<f32>() > 0.0
    }

    /// The mass map's numbers for these clouds.
    pub fn map_params(&self) -> MapParams {
        let sum: f32 = self.weights.iter().sum();
        let coverage = self.coverage.clamp(0.0, 1.0);
        let shape = self.shape.clamp(0.0, 1.0);
        MapParams {
            offsets: self.offsets,
            weights: self.weights.map(|w| w / sum),
            cut_scale_shape: [1.0 - coverage, 1.0 / coverage, shape, 1.0 - shape],
        }
    }

    /// The deck's thickness, metres.
    pub fn depth(&self) -> f32 {
        self.thickness.clamp(0.0, MOST_THICKNESS)
    }

    /// The deck's underside over the camera, metres.
    pub fn underside(&self) -> f32 {
        HEIGHT - 0.5 * self.depth()
    }

    /// How fast the clouds' light falls with their mass: `Thickness` times
    /// `DarknessK` times 0.001.
    pub fn darkness(&self) -> f32 {
        self.depth() * self.darkness_k.max(0.0) * DARKNESS_SCALE
    }

    /// The phase's g and scale, held as the game holds them.
    pub fn held_phase(&self) -> [f32; 2] {
        [self.phase[0].clamp(-1.0, 1.0), self.phase[1].max(0.0)]
    }

    /// Mass to opacity, `(mass * [0] + [1]) * [2] + [3]`, then held to
    /// 0..1. The middle is not held: mass past `OpacitySrcMax` goes past
    /// `OpacityDstMax`.
    pub fn opacity_ramp(&self) -> [f32; 4] {
        let hold = |[a, b]: [f32; 2]| [a.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        let [from, to] = hold(self.opacity_src);
        let [least, most] = hold(self.opacity_dst);
        let gain = if to == from { SHARP } else { 1.0 / (to - from) };
        [gain, -from * gain, most - least, least]
    }

    /// The deck's fade with distance: `[0] + [1] * d * d`, held to 0..1, `d`
    /// the distance from overhead in repeats of the map.
    pub fn fade() -> [f32; 2] {
        let from = (FADE_FROM * MAP_PER_METRE).powi(2);
        let to = (FADE_TO * MAP_PER_METRE).powi(2);
        [to / (to - from), -1.0 / (to - from)]
    }
}

/// How far the clouds' layers have slid. It starts at nothing with a level
/// (0x821CD518) and adds up the scroll of whatever record holds at the time
/// (0x821CD800), so a change of record changes the speed and never makes the
/// clouds jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drift {
    offsets: [[f32; 2]; 4],
}

impl Drift {
    /// Moves on by `dt` seconds at `Scroll_U`, `Scroll_V`.
    pub fn step(&mut self, scroll: [f32; 2], dt: f32) {
        // The noise repeats every 1, so whole repeats are let go to keep
        // the numbers small; the game lets them grow.
        let slide = |at: &mut f32, speed: f32| *at = (*at + speed * dt).rem_euclid(1.0);
        slide(&mut self.offsets[0][0], scroll[0]);
        slide(&mut self.offsets[1][1], scroll[1]);
    }

    /// Each layer's offset on the noise.
    pub fn offsets(&self) -> [[f32; 2]; 4] {
        self.offsets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4 * b.abs().max(1.0), "{a}, not {b}");
    }

    #[test]
    fn the_layers_scales_are_weights_that_sum_to_one() {
        let c = Clouds {
            weights: [8.0, 4.0, 2.0, 2.0],
            ..Clouds::default()
        };
        assert_eq!(c.map_params().weights, [0.5, 0.25, 0.125, 0.125]);
    }

    #[test]
    fn coverage_cuts_and_stretches_the_noise_and_shape_shares_the_profile() {
        let c = Clouds {
            coverage: 0.8,
            shape: 0.3,
            ..Clouds::default()
        };
        let [cut, scale, a, b] = c.map_params().cut_scale_shape;
        near(cut, 0.2);
        near(scale, 1.25);
        near(a, 0.3);
        near(b, 0.7);
    }

    #[test]
    fn the_first_layer_slides_along_u_the_second_along_v_and_the_rest_stand() {
        let mut d = Drift::default();
        for _ in 0..10 {
            d.step([0.008, 0.02], 0.5);
        }
        let o = d.offsets();
        near(o[0][0], 0.04);
        near(o[1][1], 0.1);
        assert_eq!([o[0][1], o[1][0]], [0.0; 2]);
        assert_eq!([o[2], o[3]], [[0.0; 2]; 2]);
        // Another speed takes over from there, without a jump.
        d.step([0.1, 0.0], 1.0);
        near(d.offsets()[0][0], 0.14);
        near(d.offsets()[1][1], 0.1);
        // No time, no movement.
        let held = d;
        d.step([0.1, 0.1], 0.0);
        assert_eq!(d, held);
    }

    #[test]
    fn the_deck_hangs_round_750_metres_by_its_thickness() {
        let c = |thickness| Clouds {
            thickness,
            ..Clouds::default()
        };
        near(c(75.0).underside(), 712.5);
        near(c(0.0).underside(), 750.0);
        // Held to 500 m.
        near(c(900.0).depth(), 500.0);
        near(c(900.0).underside(), 500.0);
    }

    #[test]
    fn the_deck_fades_from_4_to_7_km() {
        let [a, b] = Clouds::fade();
        let at = |metres: f32| (a + b * (metres * MAP_PER_METRE).powi(2)).clamp(0.0, 1.0);
        near(at(3999.0), 1.0);
        near(at(7001.0), 0.0);
        // By the square of the distance.
        near(at(5700.877), 0.5);
        near(1.0 / MAP_PER_METRE, 5600.0);
    }

    #[test]
    fn mass_becomes_opacity_through_the_records_ranges() {
        let at = |src, dst, mass: f32| {
            let c = Clouds {
                opacity_src: src,
                opacity_dst: dst,
                ..Clouds::default()
            };
            let [gain, offset, range, least] = c.opacity_ramp();
            ((mass * gain + offset) * range + least).clamp(0.0, 1.0)
        };
        near(at([0.0, 0.4], [0.0, 1.0], 0.1), 0.25);
        near(at([0.2, 0.6], [0.3, 0.8], 0.4), 0.55);
        near(at([0.2, 0.6], [0.3, 0.8], 0.2), 0.3);
        // Past the range it goes on, up to 1.
        near(at([0.0, 0.5], [0.0, 0.6], 0.75), 0.9);
        // A range of nothing is a sharp edge, not a broken number.
        near(at([0.0, 0.0], [0.0, 1.0], 0.0), 0.0);
        near(at([0.0, 0.0], [0.0, 1.0], 0.1), 1.0);
    }

    #[test]
    fn thick_clouds_darken_by_thickness_times_darkness() {
        let c = Clouds {
            thickness: 75.0,
            darkness_k: 100.0,
            phase: [-3.0, -1.0],
            ..Clouds::default()
        };
        near(c.darkness(), 7.5);
        assert_eq!(c.held_phase(), [-1.0, 0.0]);
    }

    #[test]
    fn there_are_none_without_noise_cover_or_layers() {
        let some = Clouds {
            noise: Some(crate::TextureHandle(crate::buffer::RawHandle {
                index: 0,
                generation: 0,
            })),
            coverage: 0.5,
            ..Clouds::default()
        };
        assert!(some.any());
        assert!(
            !Clouds {
                noise: None,
                ..some
            }
            .any()
        );
        assert!(
            !Clouds {
                coverage: 0.0,
                ..some
            }
            .any()
        );
        assert!(
            !Clouds {
                weights: [0.0; 4],
                ..some
            }
            .any()
        );
    }
}
