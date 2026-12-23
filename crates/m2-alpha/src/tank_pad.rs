//! A tank's drive from the pad, as the 360's tank pad handler makes it
//! (`TankInputCtl_PostPadInput` 0x82430CD8,
//! `docs/fidelity/player-slot.md`).

/// The throttle and the steering across (right positive), each -1..=1,
/// from the left stick's `across` and `along` (forward positive) and
/// `pedals`, A less X (the keys' forward less back here).
///
/// The throttle is whichever of `along` and `pedals` is larger in size
/// (`pedals` when they are the same size: inferred). The steering is
/// `across` squared, keeping its sign. The 360 remaps `along` to a circle
/// first ([`Pad_StickToCircle` 0x8242DED8]); that is not ported.
pub fn drive(across: f32, along: f32, pedals: f32) -> (f32, f32) {
    let throttle = if along.abs() > pedals.abs() {
        along
    } else {
        pedals
    };
    (throttle, across * across.abs())
}

#[cfg(test)]
mod tests {
    use super::drive;

    #[test]
    fn steering_is_squared_with_its_sign() {
        assert_eq!(drive(0.5, 0.0, 0.0).1, 0.25);
        assert_eq!(drive(-0.5, 0.0, 0.0).1, -0.25);
    }

    #[test]
    fn throttle_is_the_larger_of_stick_and_pedals() {
        assert_eq!(drive(0.0, 0.6, 0.0).0, 0.6);
        assert_eq!(drive(0.0, -0.6, 0.0).0, -0.6);
        // A over a stick held back part way, X over one held forward.
        assert_eq!(drive(0.0, -0.5, 1.0).0, 1.0);
        assert_eq!(drive(0.0, 0.5, -1.0).0, -1.0);
        assert_eq!(drive(0.0, -1.0, 1.0).0, 1.0);
    }

    #[test]
    fn keys_drive_as_before() {
        for across in [-1.0, 0.0, 1.0] {
            for pedals in [-1.0, 0.0, 1.0] {
                assert_eq!(drive(across, 0.0, pedals), (pedals, across));
            }
        }
    }
}
