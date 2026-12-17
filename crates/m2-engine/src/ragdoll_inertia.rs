//! How heavy each of a ragdoll's bodies is to turn: the pass the 360 makes
//! over a person's ragdoll when it builds it, so the light bodies between
//! heavy ones hold their joints.
//!
//! From the 360 code: the ragdoll builder 0x8218F980, after giving the
//! spine's link its 20 kg ([`m2_assets::ragdoll::SPINE_LINK_MASS`]), hands
//! every joint and the ragdoll's root body to 0x8268B068 with [`FACTOR`],
//! whose walk 0x8268ADE0 is [`balance`]. The asset's link is a box two
//! centimetres across: left at its own 1e-7 kg m2 it spins between the
//! hips and the chest with no hold on either, and a limp body folds in two
//! at the waist.

/// How much of its own inertia a body may gain for what hangs from it
/// (from the 360 code: 1.5 at 0x820BB6AC).
pub const FACTOR: f32 = 1.5;

/// The least inertia, kg m2, each body is to have about each of its own
/// axes: `None` for a body left as it is (nothing hangs from it).
///
/// `joints` are pairs of bodies, `largest` each body's largest own inertia
/// about its axes. From the 360 code (0x8268ADE0): from `root` outwards
/// over the joints, each joint once. A body with nothing hanging from it
/// keeps its own and answers it. Another is raised to the sum of its
/// hangers' answers, but to no more than [`FACTOR`] times its own largest,
/// and never to less than the largest of its hangers' answers; it answers
/// its own and that sum together, held to the same two bounds.
pub fn balance(joints: &[(usize, usize)], root: usize, largest: &[f32]) -> Vec<Option<f32>> {
    let mut left = joints.to_vec();
    let mut floors = vec![None; largest.len()];
    walk(&mut left, root, largest, &mut floors);
    floors
}

fn walk(
    left: &mut Vec<(usize, usize)>,
    body: usize,
    largest: &[f32],
    floors: &mut [Option<f32>],
) -> f32 {
    let mut hangers = Vec::new();
    left.retain(|&(a, b)| {
        let other = match body {
            _ if a == body => b,
            _ if b == body => a,
            _ => return true,
        };
        hangers.push(other);
        false
    });
    let (mut sum, mut most) = (0.0f32, 0.0f32);
    for h in hangers {
        let answer = walk(left, h, largest, floors);
        sum += answer;
        most = most.max(answer);
    }
    let Some(&own) = largest.get(body) else {
        return 0.0;
    };
    if sum == 0.0 {
        return own;
    }
    let bound = own * FACTOR;
    let floor = sum.min(bound).max(most);
    floors[body] = Some(floor);
    (own + sum).min(bound).max(floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light link between two heavy bodies turns as hard as the heaviest
    /// of what hangs from it; the ends of the chain keep their own.
    #[test]
    fn a_light_link_takes_its_hangers_inertia() {
        // Hips 0.24, link 1e-7, chest 0.32, arm 0.04, leg 0.10.
        let own = [0.24, 1e-7, 0.32, 0.04, 0.10];
        let floors = balance(&[(1, 0), (2, 1), (3, 2), (4, 0)], 0, &own);
        assert_eq!((floors[3], floors[4]), (None, None));
        // The chest: its arm's 0.04 (under its own, so it keeps its own);
        // it answers 0.36.
        assert_eq!(floors[2], Some(0.04));
        assert!((floors[1].unwrap() - 0.36).abs() < 1e-6);
        // The hips: 1.5 times their own.
        assert!((floors[0].unwrap() - 0.36).abs() < 1e-6);
    }

    /// Many hangers raise a body by the factor at most, and a joint back
    /// to a body already seen is not walked twice.
    #[test]
    fn a_body_gains_half_its_own_at_most() {
        let floors = balance(&[(0, 1), (0, 2), (0, 3), (1, 2)], 0, &[1.0; 4]);
        assert_eq!(floors[0], Some(1.5));
        assert!(balance(&[], 0, &[1.0]) == [None]);
        assert!(balance(&[(5, 6)], 9, &[1.0]) == [None]);
    }
}
