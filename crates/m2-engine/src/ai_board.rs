//! Which entrance and seat of a vehicle a soldier boards by, and the
//! claims that keep two of them off one seat.
//!
//! From the 360 code:
//! - The entrance pick (0x8229D388, [`seats::ai_pick_entrance`]): every
//!   entrance a person may use (no `bHijackOnly`, no `bLadder`) scored
//!   1 / (d² + 1), a tenth of that for one within r of the vehicle's middle
//!   when the person stands farther than r from it, r = 0.6 x the box's
//!   width; the best scored.
//! - The seat claim (0x8229C058, [`seats::claim_stands`]): the picked
//!   entrance's distance scores the claim 100 / (d² + 100); it is kept
//!   with the claimant and 20.0 (`RuntimeClaim`, store 0x83656DB4, keyed by
//!   the seat) and stands unless a claimant at least as well placed takes
//!   it. A person already a rider claims nothing.
//!
//! Inferred: the box is the model's bounds (the 360 reads the vehicle's
//! own box, 0x82184598 and 0x82182FF8, default 4 m wide); the seat is the
//! first in `SeatLink` order with a `CanEnter` row naming the entrance
//! (the 360 takes the entrance link's seat, 0x8229EF78).

use std::collections::HashMap;

use m2_math::glam::{Mat4, Vec3};

use crate::seats::{self, Entrance, SeatClaim, VehicleSeats};
use crate::vehicle::VehicleSpec;

/// The entrance (name hash), the seat it leads to (name hash) and the
/// entrance's world point that a person at `person` boards vehicle
/// `spec` placed at `vehicle_at` by. `None`: no entrance data, or none it
/// may use leads to a seat.
pub fn pick_entrance(
    spec: &VehicleSpec,
    vehicle_at: Mat4,
    person: Vec3,
) -> Option<(u32, u32, Vec3)> {
    pick_from(
        &spec.entrances,
        spec.seating.as_deref(),
        spec.bounds,
        vehicle_at,
        person,
    )
}

/// [`pick_entrance`] from its parts.
pub fn pick_from(
    entrances: &[(Entrance, Vec3)],
    seating: Option<&VehicleSeats>,
    bounds: (Vec3, Vec3),
    vehicle_at: Mat4,
    person: Vec3,
) -> Option<(u32, u32, Vec3)> {
    let seating = seating?;
    let seat_of = |e: u32| {
        seating
            .seats
            .iter()
            .find(|s| s.rows.iter().any(|r| r.can_enter && r.link_name == e))
            .map(|s| s.name)
    };
    let width = (bounds.1.x - bounds.0.x).abs();
    let width = if width > 0.0 {
        width
    } else {
        seats::AI_DEFAULT_BOX_WIDTH
    };
    let places: Vec<(usize, Vec3, seats::EntranceParams)> = entrances
        .iter()
        .enumerate()
        .filter(|(_, (e, _))| seat_of(e.name).is_some())
        .map(|(i, (e, local))| (i, vehicle_at.transform_point3(*local), e.params))
        .collect();
    let middle = vehicle_at.w_axis.truncate();
    let (k, _) = seats::ai_pick_entrance(person, middle, width, &places)?;
    let at = places.iter().find(|p| p.0 == k)?.1;
    let e = entrances[k].0.name;
    Some((e, seat_of(e)?, at))
}

/// The seat claims (`RuntimeClaim`): by vehicle and seat.
pub type Claims = HashMap<(u32, u32), SeatClaim>;

/// Whether `claimant` may claim `vehicle`'s `seat` with `score`
/// ([`seats::claim_score`] of its entrance's distance squared): the seat
/// is unclaimed, theirs, or their score is at least the holder's.
pub fn may_claim(claims: &Claims, vehicle: u32, seat: u32, claimant: u32, score: f32) -> bool {
    seats::claim_stands(claims.get(&(vehicle, seat)), claimant, score)
}

/// Claims the seat when [`may_claim`] allows it; true if it is now
/// theirs.
pub fn claim(claims: &mut Claims, vehicle: u32, seat: u32, claimant: u32, score: f32) -> bool {
    if !may_claim(claims, vehicle, seat, claimant, score) {
        return false;
    }
    claims.insert(
        (vehicle, seat),
        SeatClaim {
            claimant,
            score,
            hold: seats::CLAIM_HOLD,
        },
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seats::{EntranceParams, EntranceToSeatRow, Seat, SeatFlags};

    fn seat(name: u32, entrance: u32) -> Seat {
        Seat {
            name,
            hardpoint: None,
            driver: name == 1,
            gunner: false,
            hijackable: false,
            player_use: true,
            toss_speed: 0.0,
            min_ditch_speed: 5.0,
            rows: vec![EntranceToSeatRow {
                link_name: entrance,
                can_enter: true,
                can_exit: true,
            }],
            links: Vec::new(),
            turret: None,
            flags: SeatFlags::default(),
            camera: None,
        }
    }

    /// A soldier on the car's right boards by the right door, not the
    /// driver's on the far side (its score cut to a tenth), and takes
    /// that door's seat; one standing by the driver's door takes it.
    #[test]
    fn a_soldier_boards_by_the_door_on_his_side() {
        let plain = EntranceParams::default();
        let entrances = [
            (
                Entrance {
                    name: 10,
                    hardpoint: None,
                    params: plain,
                },
                Vec3::new(1.0, 0.0, 0.0),
            ),
            (
                Entrance {
                    name: 20,
                    hardpoint: None,
                    params: plain,
                },
                Vec3::new(-1.0, 0.0, 0.0),
            ),
        ];
        let seating = VehicleSeats {
            seats: vec![seat(1, 10), seat(2, 20)],
            ..VehicleSeats::default()
        };
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let at = Mat4::from_translation(Vec3::new(100.0, 0.0, 50.0));
        let right = Vec3::new(97.0, 0.0, 50.0);
        assert_eq!(
            pick_from(&entrances, Some(&seating), bounds, at, right),
            Some((20, 2, Vec3::new(99.0, 0.0, 50.0)))
        );
        let left = Vec3::new(101.5, 0.0, 50.0);
        assert_eq!(
            pick_from(&entrances, Some(&seating), bounds, at, left).map(|p| p.1),
            Some(1)
        );
        assert_eq!(pick_from(&entrances, None, bounds, at, left), None);
    }

    /// Two soldiers after one seat: the nearer keeps it, an equal one
    /// takes it over (0x8229C058).
    #[test]
    fn the_nearer_soldier_keeps_the_seat() {
        let mut c = Claims::new();
        assert!(claim(&mut c, 5, 1, 100, seats::claim_score(4.0)));
        assert!(!may_claim(&c, 5, 1, 200, seats::claim_score(9.0)));
        assert!(may_claim(&c, 5, 2, 200, seats::claim_score(9.0)));
        assert!(claim(&mut c, 5, 1, 200, seats::claim_score(4.0)));
        assert_eq!(c[&(5, 1)].claimant, 200);
    }
}
