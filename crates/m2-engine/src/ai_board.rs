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

use crate::seats::{self, Entrance, Seat, SeatClaim, VehicleSeats};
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

/// A seat's type, as an `Enter` goal's `Role` mask picks them
/// (0x8230CD20): 4 the driver's, 2 a gunner's, 1 a passenger's; a tank's
/// driver, who fires too, is 6.
pub fn seat_type(s: &Seat) -> i32 {
    let bits = i32::from(s.driver) * 4 + i32::from(s.gunner) * 2;
    if bits == 0 { 1 } else { bits }
}

/// The seat an `Enter` goal takes, and the entrance it is got into by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Boarding {
    /// The seat's and the entrance's name hashes.
    pub seat: u32,
    pub entrance: u32,
    pub driver: bool,
    /// The entrance's world point, and how near it (in three dimensions)
    /// they get on: its `UseDistance`.
    pub at: Vec3,
    pub reach: f32,
}

/// The seat an AI at `person` sent into vehicle `spec`, placed at
/// `vehicle_at`, goes for: of those `role` allows (a mask over
/// [`seat_type`]) that are `free` (given its name and its entrance's
/// distance squared: nobody in it, and no better claim on it), each by its
/// best entrance ([`seats::ai_pick_entrance`]), the one with the highest
/// worth + 1 / (d² + 1) of its entrance's distance. A seat is worth its
/// type: 4 the driver's, 2 more when its rider fires, 1 a passenger's
/// (0x8229D840).
///
/// Inferred: a seat's entrances are those its `CanEnter` rows name.
pub fn pick_seat(
    spec: &VehicleSpec,
    vehicle_at: Mat4,
    person: Vec3,
    role: i32,
    free: impl Fn(u32, f32) -> bool,
) -> Option<Boarding> {
    pick_seat_from(
        &spec.entrances,
        spec.seating.as_deref()?,
        spec.bounds,
        vehicle_at,
        person,
        role,
        free,
    )
}

/// [`pick_seat`] from its parts.
pub fn pick_seat_from(
    entrances: &[(Entrance, Vec3)],
    seating: &VehicleSeats,
    (lo, hi): (Vec3, Vec3),
    vehicle_at: Mat4,
    person: Vec3,
    role: i32,
    free: impl Fn(u32, f32) -> bool,
) -> Option<Boarding> {
    let width = (hi.x - lo.x).abs();
    let width = if width > 0.0 {
        width
    } else {
        seats::AI_DEFAULT_BOX_WIDTH
    };
    let middle = vehicle_at.w_axis.truncate();
    let mut best: Option<(f32, Boarding)> = None;
    for s in seating.seats.iter().filter(|s| seat_type(s) & role != 0) {
        let places: Vec<_> = (entrances.iter().enumerate())
            .filter(|(_, (e, _))| s.rows.iter().any(|r| r.can_enter && r.link_name == e.name))
            .map(|(i, (e, local))| (i, vehicle_at.transform_point3(*local), e.params))
            .collect();
        let Some((k, d2)) = seats::ai_pick_entrance(person, middle, width, &places) else {
            continue;
        };
        if !free(s.name, d2) {
            continue;
        }
        let score = seat_type(s) as f32 + 1.0 / (d2 + 1.0);
        if best.as_ref().is_none_or(|b| score > b.0) {
            let (entrance, local) = &entrances[k];
            let boarding = Boarding {
                seat: s.name,
                entrance: entrance.name,
                driver: s.driver,
                at: vehicle_at.transform_point3(*local),
                reach: entrance.params.use_distance,
            };
            best = Some((score, boarding));
        }
    }
    best.map(|b| b.1)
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
    use crate::seats::{EntranceParams, EntranceToSeatRow, SeatFlags};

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
            die_action: Default::default(),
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

    /// Sent into a car with no role he takes the wheel, whichever side he
    /// stands on; a gunner's role takes the gun; with the wheel taken, the
    /// gun; as a passenger, the passenger's seat (0x8229D840, 0x8230CD20).
    #[test]
    fn an_order_picks_the_seat_its_role_allows_and_is_worth_most() {
        let e = |name, x: f32, z: f32| {
            let params = EntranceParams {
                use_distance: 2.0,
                ..EntranceParams::default()
            };
            let hardpoint = None;
            let e = Entrance {
                name,
                hardpoint,
                params,
            };
            (e, Vec3::new(x, 0.0, z))
        };
        let entrances = [e(10, 1.0, 0.0), e(20, -1.0, 0.0), e(30, 0.0, -2.0)];
        let gun = Seat {
            gunner: true,
            ..seat(3, 30)
        };
        let seating = VehicleSeats {
            seats: vec![seat(2, 20), gun, seat(1, 10)],
            ..VehicleSeats::default()
        };
        let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
        let right = Vec3::new(-3.0, 0.0, 0.0);
        let pick = |role, taken: &[u32]| {
            pick_seat_from(
                &entrances,
                &seating,
                bounds,
                Mat4::IDENTITY,
                right,
                role,
                |s, _| !taken.contains(&s),
            )
            .map(|b| b.seat)
        };
        assert_eq!(pick(-1, &[]), Some(1));
        assert_eq!(pick(-1, &[1]), Some(3));
        assert_eq!(pick(2, &[]), Some(3));
        assert_eq!(pick(1, &[]), Some(2));
        assert_eq!(pick(4, &[1]), None);
        // `nodriver`.
        assert_eq!(pick(-5, &[]), Some(3));
    }
}
