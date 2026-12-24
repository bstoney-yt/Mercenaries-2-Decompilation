//! Which of a vehicle's lamps its driver's inputs light
//! (`VehLights_FromInputs` 0x82277020, docs/fidelity/turrets-and-lights.md).

use crate::model::Lamps;

/// The brake and reversing lamps; the head lamps wait for a night.
///
/// `gear` is the gearbox's (0 reverse), `None` with no gearbox; `x` is the
/// brake/reverse input (X) held; `braking` is brake force or handbrake.
///
/// From the 360 code, for a car: reversing lamps while its virtual +0x13C
/// holds and X is above 0, brake lamps while its virtual +0x140 or
/// handbrake is above 0 and the reversing lamps are off. That +0x13C is
/// reverse gear and +0x140 the brake force is inferred.
///
/// Inferred stand-in for a vehicle with no gearbox here (a tank): it
/// reverses while X is held and is not braking it.
pub fn from_inputs(gear: Option<usize>, x: bool, braking: bool) -> Lamps {
    let reverse = x
        && match gear {
            Some(gear) => gear == 0,
            None => !braking,
        };
    Lamps {
        brake: braking && !reverse,
        reverse,
        head: false,
    }
}

#[cfg(test)]
mod tests {
    use super::from_inputs;

    fn lit(gear: Option<usize>, x: bool, braking: bool) -> (bool, bool) {
        let l = from_inputs(gear, x, braking);
        assert!(!l.head);
        (l.brake, l.reverse)
    }

    #[test]
    fn reversing_lamps_need_reverse_gear_and_x() {
        assert_eq!(lit(Some(0), true, false), (false, true));
        assert_eq!(lit(Some(0), false, false), (false, false));
        assert_eq!(lit(Some(1), true, false), (false, false));
    }

    #[test]
    fn brake_lamps_light_from_braking_but_not_while_reversing() {
        assert_eq!(lit(Some(1), true, true), (true, false));
        assert_eq!(lit(Some(3), false, true), (true, false));
        assert_eq!(lit(Some(0), false, true), (true, false));
        assert_eq!(lit(Some(0), true, true), (false, true));
    }

    #[test]
    fn with_no_gearbox_x_reverses_unless_it_brakes() {
        assert_eq!(lit(None, true, false), (false, true));
        assert_eq!(lit(None, true, true), (true, false));
        assert_eq!(lit(None, false, true), (true, false));
        assert_eq!(lit(None, false, false), (false, false));
    }
}
