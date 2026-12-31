//! Which of a vehicle's lamps its driver's inputs light
//! (`VehLights_FromInputs` 0x82277020, docs/fidelity/turrets-and-lights.md).

use m2_assets::model::{PartStates, STATE_INTACT};

use crate::model::Lamps;
use crate::vehicle_damage::{DamageModel, PartDamage};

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

/// Whether the lamp on node `lamp` is broken, and so stays dark: the part it
/// belongs to is no longer intact, dented as much as thrown off.
///
/// From the 360 code: a lamp's part is the one named by its node's parent's
/// parent (0x82404F10), and the lamp is dropped for good once that part's
/// state is any but the intact one (0x822774A8). A lamp whose grandparent is
/// no part never breaks. Inferred: a part that starts in another state than
/// the intact one leaves its lamp whole until it changes. Here the part's
/// state as it stands is asked: no message seen brings a part back to intact.
pub fn broken(model: &DamageModel, parts: &PartDamage, lamp: u16) -> bool {
    let parent = |n: u16| model.nodes.get(usize::from(n))?.parent;
    let part = parent(lamp)
        .and_then(parent)
        .and_then(|n| model.nodes.get(usize::from(n)))
        .and_then(|n| model.part_named(n.name_hash));
    let Some(k) = part else { return false };
    let machine = &model.states.machines[k];
    let state = parts.state.get(k).copied().flatten();
    state != PartStates::intact_state(machine)
        && state
            .and_then(|s| machine.states.get(s))
            .is_some_and(|s| s.0 != STATE_INTACT)
}

#[cfg(test)]
mod tests {
    use super::{broken, from_inputs};
    use crate::vehicle_damage::{DamageModel, PartDamage};
    use m2_assets::model::{Node, PartMachine, PartStates, STATE_INTACT, StateActs};
    use m2_math::glam::Mat4;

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

    /// Two rear quarters (parts 1 and 2), each a panel (3, 4) with a lamp on
    /// it (5, 6), and a lamp (7) on a panel (8) of no part.
    #[test]
    fn a_lamp_is_dark_once_its_part_is_hurt_and_the_others_are_not() {
        const HURT: u32 = 0x11;
        let parents = [None, Some(0), Some(0), Some(1), Some(2)];
        let parents = parents
            .iter()
            .copied()
            .chain([Some(3), Some(4), Some(8), Some(0)]);
        let nodes: Vec<Node> = (100..)
            .zip(parents)
            .map(|(name_hash, parent)| Node {
                name_hash,
                parent,
                ..Default::default()
            })
            .collect();
        let quarter = |node: u16| PartMachine {
            node: Some(node),
            states: vec![
                (STATE_INTACT, vec![(node + 2, true)]),
                (0x22, vec![(node + 2, true)]),
            ],
            starts: [None; 2],
            acts: vec![
                StateActs {
                    on: vec![(HURT, 0x22)],
                    ..StateActs::default()
                },
                StateActs::default(),
            ],
        };
        let model = DamageModel {
            states: PartStates {
                switchable: vec![3, 4],
                machines: vec![quarter(1), quarter(2)],
                ..PartStates::default()
            },
            rest: vec![Mat4::IDENTITY; nodes.len()],
            nodes,
            boxes: vec![None; 2],
        };
        let mut parts = PartDamage::new(&model, &Default::default());
        let dark = |p: &PartDamage| [5, 6, 7].map(|n| broken(&model, p, n));
        assert_eq!(dark(&parts), [false; 3]);
        // The left quarter dented, its panel and lamp still shown.
        parts.send(&model, 0, HURT);
        assert_eq!(dark(&parts), [true, false, false]);
        parts.send(&model, 1, HURT);
        assert_eq!(dark(&parts), [true, true, false]);
    }
}
