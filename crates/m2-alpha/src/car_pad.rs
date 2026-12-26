//! A car's and a motorbike's steering from the pad, as the original's pad
//! handler makes it (`VehInputCtl_PostPadInput` 0x8242FCC0,
//! `docs/fidelity/animation-system.md`).

/// The steering across, right positive, -1..=1, from the left stick's raw
/// axes (-1..=1, up positive, no dead zone cut).
///
/// - The stick's dead zone first (0x8285A770,
///   [`m2_engine::pad_camera::stick`]), as the right stick's. **Inferred**
///   for the left: its half of the same read; a quarter push then asks
///   nothing, as measured in the original.
/// - Then `Pad_StickToCircle` (0x8242DED8): at a radius r, `x (1 - r + √2)`,
///   held to ±1.
///
/// The car itself shapes it once more while a player's character is aboard
/// ([`m2_engine::tuning::PlayerCar::steering`]).
pub fn steer(x: f32, y: f32) -> f32 {
    let [x, y] = m2_engine::pad_camera::stick(x, y);
    (x * (1.0 - x.hypot(y) + std::f32::consts::SQRT_2)).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::steer;
    use m2_engine::tuning::PlayerCar;

    /// What the wheel is asked for a push straight across, against the
    /// share of the full push's wheel angle the original's came to: 0 of it
    /// for a quarter push, and 3.1 / 27.0 and 2.5 / 20.5 for a half push
    /// (measured 2026-12-26, issue 1752).
    #[test]
    fn a_push_asks_what_the_originals_wheel_showed() {
        let asked = |push| PlayerCar::steering(steer(push, 0.0));
        assert_eq!((asked(0.0), asked(0.25), asked(-0.25)), (0.0, 0.0, 0.0));
        assert!((asked(1.0) - 1.0).abs() < 1e-5 && (asked(-1.0) + 1.0).abs() < 1e-5);
        for measured in [3.1 / 27.0, 2.5 / 20.5] {
            let half = asked(0.5);
            assert!((half / measured - 1.0).abs() < 0.15, "{half} {measured}");
        }
        assert_eq!(asked(0.5), -asked(-0.5));
    }

    /// The remap's point: on the diagonal of its round gate the stick still
    /// steers nearly all the way (the dead zone, cut on each axis, takes the
    /// rest), where the axis alone is at 0.6.
    #[test]
    fn a_diagonal_push_steers_nearly_fully() {
        let d = std::f32::consts::FRAC_1_SQRT_2;
        assert!((m2_engine::pad_camera::stick(d, d)[0] - 0.6).abs() < 0.01);
        assert!((steer(d, d) - 0.94).abs() < 0.01, "{}", steer(d, d));
        assert_eq!(steer(-d, d), -steer(d, d));
    }
}
