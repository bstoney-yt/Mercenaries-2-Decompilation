//! The sea's waves and its height at a point.
//!
//! From the 360 code:
//!
//! - `Water_Init` (0x821D1370) calls `Water_BuildWaves` (0x821D1B48),
//!   which builds [`WAVES`], 20 fixed waves, into the table at 0x82B7FF50
//!   (20-byte records, `WaterWave_Make` 0x821D10F8). Each wave is made
//!   from a direction angle, a wavelength and an amplitude that is always
//!   the wavelength over 100. Its record holds `k sin a`, `k cos a`,
//!   `1/k`, the amplitude and the angular speed `sqrt(9.18 k)`, with
//!   `k = 2 pi / wavelength`: deep-water waves under [`GRAVITY`].
//! - The sum of the amplitudes, [`RISE`], is kept at 0x82B800E0.
//! - `Water_SampleHeight` (0x821D1498) gives the height at a point. It
//!   rejects a point more than [`RISE`] above the water's level, and then
//!   adds the first wave only: `level - A cos(k (sin a x + cos a z) - w t)`.
//!   The sine is read from the 8,192-entry table at 0x82B56558, a quarter
//!   turn back. `t` is the water object's clock (+0x870).
//! - Its one caller, `Water_IsBelowSurface` (0x821A7DD0), takes a point
//!   as under the water when it is at or below that height. That test is
//!   the gate of the water action's share under the water (0x821A7ED0,
//!   [`crate::durability::submerged_share`]).
//!
//! - `Water_HeightAt` (0x821D15A0), the height boats' floats
//!   (0x82199D40) and the water action's hull points read, finds the
//!   water body under the point (0x821D28D8), refuses a point more than
//!   [`RISE`] above its level, and adds the waves in table order, the
//!   first always and each next one while its amplitude is over
//!   [`SURFACE_LEAST`] ([`surface`]): the first five, 0.444 m at most. A
//!   caller can ask for one more term (a moving surface, 0x821D2F80);
//!   boats and hull points do not.
//!
//! - The renderer packs all 20 into its water shader's one `Waves`
//!   constant (0x821D7610: 30 vectors, five groups of four waves, six rows
//!   each). How that shader sums them is not readable, so the port's
//!   water shader keeps its own sum of these waves' slopes.

/// One wave: its direction (radians), its wavelength and its amplitude
/// (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    pub angle: f32,
    pub wavelength: f32,
    pub amplitude: f32,
}

impl Wave {
    const fn new(angle: f32, wavelength: f32) -> Self {
        Self {
            angle,
            wavelength,
            amplitude: wavelength / 100.0,
        }
    }

    /// Its wavenumber, radians a metre.
    pub fn k(&self) -> f32 {
        std::f32::consts::TAU / self.wavelength
    }

    /// Its angular speed, radians a second: deep water under [`GRAVITY`].
    pub fn omega(&self) -> f32 {
        (GRAVITY * self.k()).sqrt()
    }

    /// Its phase at world (`x`, `z`) after `t` seconds.
    pub fn phase(&self, x: f32, z: f32, t: f32) -> f32 {
        let (s, c) = self.angle.sin_cos();
        self.k() * (s * x + c * z) - self.omega() * t
    }

    /// How far it lifts the water at world (`x`, `z`) after `t` seconds.
    pub fn lift(&self, x: f32, z: f32, t: f32) -> f32 {
        -self.amplitude * self.phase(x, z, t).cos()
    }
}

/// The gravity the waves' speeds are worked out with, m/s².
pub const GRAVITY: f32 = 9.18;

/// The 20 waves of `Water_BuildWaves` (0x821D1B48), in its order.
pub const WAVES: [Wave; 20] = [
    Wave::new(0.319, 14.52),
    Wave::new(-0.473, 12.24),
    Wave::new(-0.297, 6.54),
    Wave::new(-0.187, 6.06),
    Wave::new(0.627, 5.04),
    Wave::new(0.055, 4.08),
    Wave::new(0.209, 3.66),
    Wave::new(-0.165, 3.54),
    Wave::new(-0.627, 3.24),
    Wave::new(-0.132, 3.06),
    Wave::new(0.638, 2.82),
    Wave::new(-0.253, 2.52),
    Wave::new(0.011, 2.34),
    Wave::new(-0.253, 2.04),
    Wave::new(-0.990, 2.04),
    Wave::new(0.627, 1.68),
    Wave::new(-0.825, 1.50),
    Wave::new(-0.561, 1.26),
    Wave::new(0.022, 1.08),
    Wave::new(0.176, 0.96),
];

/// The most the waves lift the sea, metres: their amplitudes summed
/// (0x82B800E0, 0.8022).
pub const RISE: f32 = 0.8022;

/// The sea's height at world (`x`, `z`) after `t` seconds, its still
/// level `level`, as `Water_SampleHeight` (0x821D1498) gives it: the
/// level and the first wave.
pub fn height(level: f32, x: f32, z: f32, t: f32) -> f32 {
    level + WAVES[0].lift(x, z, t)
}

/// The least amplitude of a wave `Water_HeightAt` (0x821D15A0) adds past
/// the first, metres (the float at 0x820B8170, compared with each next
/// wave's amplitude).
pub const SURFACE_LEAST: f32 = 0.05;

/// The sea's surface at world (`x`, `z`) after `t` seconds, its still
/// level `level`, as `Water_HeightAt` (0x821D15A0) gives it to boats'
/// floats: the level and the waves in table order, the first always and
/// each next one while its amplitude is over [`SURFACE_LEAST`].
pub fn surface(level: f32, x: f32, z: f32, t: f32) -> f32 {
    let mut h = level + WAVES[0].lift(x, z, t);
    for w in WAVES[1..]
        .iter()
        .take_while(|w| w.amplitude > SURFACE_LEAST)
    {
        h += w.lift(x, z, t);
    }
    h
}

/// Whether a point at height `y` over world (`x`, `z`) is under the sea
/// after `t` seconds (`Water_IsBelowSurface`, 0x821A7DD0): never more
/// than [`RISE`] above its level, and otherwise at or below
/// [`height`].
pub fn below(level: f32, x: f32, y: f32, z: f32, t: f32) -> bool {
    y <= level + RISE && y <= height(level, x, z, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rise_is_the_amplitudes_summed() {
        let sum: f32 = WAVES.iter().map(|w| w.amplitude).sum();
        assert!((sum - RISE).abs() < 1e-4, "{sum}");
        assert!((WAVES[0].amplitude - 0.1452).abs() < 1e-6);
    }

    #[test]
    fn waves_run_at_deep_water_speed() {
        // The first wave: k = 2 pi / 14.52 = 0.4327, so w = 1.993 rad/s.
        let w = WAVES[0];
        assert!((w.k() - 0.4327).abs() < 1e-3);
        assert!((w.omega() - (9.18f32 * w.k()).sqrt()).abs() < 1e-6);
        assert!((w.omega() - 1.993).abs() < 1e-3);
        // A crest moves on by w / k = sqrt(g / k) metres a second.
        let speed = w.omega() / w.k();
        let (s, c) = w.angle.sin_cos();
        let t = 0.7;
        let at = w.lift(0.0, 0.0, 0.0);
        let later = w.lift(s * speed * t, c * speed * t, t);
        assert!((at - later).abs() < 1e-4, "{at} {later}");
    }

    #[test]
    fn the_height_is_the_level_and_the_first_wave() {
        // At the origin at time 0 the first wave is at its trough.
        assert!((height(2.0, 0.0, 0.0, 0.0) - (2.0 - 0.1452)).abs() < 1e-6);
        // Half a wavelength along its direction, its crest.
        let w = WAVES[0];
        let (s, c) = w.angle.sin_cos();
        let half = w.wavelength * 0.5;
        assert!((height(2.0, s * half, c * half, 0.0) - (2.0 + 0.1452)).abs() < 1e-4);
        // Under at the trough's height, not just above it.
        assert!(below(2.0, 0.0, 1.85, 0.0, 0.0));
        assert!(!below(2.0, 0.0, 1.86, 0.0, 0.0));
        // Never more than the rise above the level.
        assert!(!below(2.0, 0.0, 2.81, 0.0, 0.0));
    }

    #[test]
    fn the_surface_adds_the_first_five_waves() {
        // Waves over 0.05 m: 14.52, 12.24, 6.54, 6.06 and 5.04 m.
        let taken: Vec<f32> = std::iter::once(WAVES[0])
            .chain(
                WAVES[1..]
                    .iter()
                    .copied()
                    .take_while(|w| w.amplitude > SURFACE_LEAST),
            )
            .map(|w| w.wavelength)
            .collect();
        assert_eq!(taken, [14.52, 12.24, 6.54, 6.06, 5.04]);
        let most: f32 = WAVES[..5].iter().map(|w| w.amplitude).sum();
        assert!((most - 0.444).abs() < 1e-4, "{most}");
        // The five summed, nothing else, anywhere and at any time.
        for &(x, z, t) in &[(0.0, 0.0, 0.0), (3.7, -11.2, 4.5), (-40.0, 25.0, 100.0)] {
            let five: f32 = WAVES[..5].iter().map(|w| w.lift(x, z, t)).sum();
            assert!((surface(1.0, x, z, t) - (1.0 + five)).abs() < 1e-5);
            assert!((surface(1.0, x, z, t) - 1.0).abs() <= most + 1e-5);
        }
    }
}
