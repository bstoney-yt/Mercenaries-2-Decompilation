//! Which vehicles can be hijacked, and how: the template database links a
//! vehicle to an entrance template (`Vehicle Entrance (Action Hijack)
//! (M1A2)`) through an `EntranceLink`, and the entrance's
//! `EntranceParameters` name the script that plays the hijack
//! (`hijack_m1a2`), where on the vehicle it starts (`DriverHatch`,
//! `front_left`) and from how far.
//!
//! A vehicle with no such link (the plain UH-1, every car) can't be
//! hijacked; its seats are only got into.
//!
//! The fields are known by hash only; what each holds was read from the
//! values the hijackable vehicles give (round H2): the script field holds
//! the name hash of a script in `vz.wad`, the point field a hardpoint name
//! hash, the radius metres (1 at a tank's hatch, 2-5 at a helicopter's
//! door). Their names were matched by hash later: `HijackScript`,
//! `DoorName`, `UseDistance` and `bHijackOnly`. So the "point" is the
//! entrance's door, not where the entrance is: that is its link's
//! `Hardpoint`.
//!
//! Where the crewman's clips play is [`crew_fit`] and [`crew_frame`].

use std::collections::HashMap;

use m2_assets::{Layer, name_hash};
use m2_math::glam::{Mat4, Quat, Vec3};

use crate::tuning::Table;

/// `EntranceLink`'s field naming the entrance template (the same key as
/// `PhysicalLink`'s link field; its name is unknown).
const LINK: u32 = 0x5470_4554;
/// `EntranceParameters`' fields: `HijackScript`, `DoorName` and
/// `UseDistance` (names matched by hash).
const SCRIPT: u32 = 0x2c5d_34dc;
const POINT: u32 = 0xa841_3df8;
const RADIUS: u32 = 0xffc5_4ecf;
/// `bHijackOnly` (name matched by hash): 0 on the helicopters' entrances
/// (the AH-1Z's, Mi-35's, ...), 1 on the rest.
const FLAG: u32 = 0x2920_51f3;

/// A way to hijack a vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HijackEntrance {
    /// The entrance template's id.
    pub entrance: u32,
    /// The name hash of the script that plays it (`hijack_m1a2`): its
    /// global `StartHijack(hijacker, hijackee, seat, vehicle)` starts it.
    pub script: u32,
    /// Its `DoorName` (`DriverHatch`), when it gives one (the bank
    /// truck's doesn't): the door it opens, whose name is also a node's.
    pub point: Option<u32>,
    /// How near the hijacker must be, metres.
    pub radius: f32,
    /// The link's own `Hardpoint` and `Name`, as name hashes.
    pub hardpoint: Option<u32>,
    pub name: Option<u32>,
    /// Field `292051f3` (see [`FLAG`]).
    pub flag: Option<u32>,
}

/// Every template's hijack entrances, by template id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, Vec<HijackEntrance>> {
    let links = Table::new(db, "EntranceLink");
    let params = Table::new(db, "EntranceParameters");
    let nonzero = |v: Option<u32>| v.filter(|&v| v != 0);
    let mut out: HashMap<u32, Vec<HijackEntrance>> = HashMap::new();
    for vehicle in links.templates() {
        for r in links.of_template(vehicle) {
            let Some(entrance) = links.word(r, LINK) else {
                continue;
            };
            let Some(p) = params.of_template(entrance).first() else {
                continue;
            };
            let Some(script) = nonzero(params.word(p, SCRIPT)) else {
                continue;
            };
            out.entry(vehicle).or_default().push(HijackEntrance {
                entrance,
                script,
                point: nonzero(params.word(p, POINT)),
                radius: params.float(p, RADIUS).unwrap_or(0.0),
                hardpoint: nonzero(links.word(r, name_hash("Hardpoint"))),
                name: nonzero(links.word(r, name_hash("Name"))),
                flag: params.word(p, FLAG),
            });
        }
    }
    out
}

/// Every template's entrances' points, by template id, as name hashes:
/// each `EntranceLink`'s entrance's `EntranceParameters` point
/// (`DriverHatch`, `front_left`), else the link's own `Hardpoint`;
/// whether or not a script hijacks through it (unlike [`read`]). A seat
/// got into through `DriverHatch` (the AMX30's, the M1A2's) is inside:
/// the PC footage of the AMX30 shows her on top only while climbing in,
/// not while driving.
pub fn entrance_points(db: &Layer<'_>) -> HashMap<u32, Vec<u32>> {
    let links = Table::new(db, "EntranceLink");
    let params = Table::new(db, "EntranceParameters");
    let hardpoint = name_hash("Hardpoint");
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    for vehicle in links.templates() {
        for r in links.of_template(vehicle) {
            let point = links
                .word(r, LINK)
                .and_then(|e| params.of_template(e).first())
                .and_then(|p| params.word(p, POINT))
                .filter(|&p| p != 0)
                .or_else(|| links.word(r, hardpoint).filter(|&h| h != 0));
            if let Some(p) = point {
                out.entry(vehicle).or_default().push(p);
            }
        }
    }
    out
}

/// Every template's `VehicleAnimationSet`: the class and name (`Tank`,
/// `M1A2`, as name hashes) the animation tables pick a vehicle's
/// characters' clips by ([`m2_assets::animation_table::vehicle_clip`]).
pub fn animation_sets(db: &Layer<'_>) -> HashMap<u32, (u32, u32)> {
    let sets = Table::new(db, "VehicleAnimationSet");
    let (class, name) = (name_hash("VehicleClass"), name_hash("VehicleName"));
    let mut out = HashMap::new();
    for t in sets.templates() {
        if let Some(r) = sets.of_template(t).first()
            && let (Some(c), Some(n)) = (sets.word(r, class), sets.word(r, name))
        {
            out.insert(t, (c, n));
        }
    }
    out
}

/// Every template's starting part states, by template id: each
/// `OSMStateParameter`'s `Name` (the part's node name hash) and the state
/// it starts in (field `934a57ed`). Round J1 (2026-10-07): the soft-top
/// M151s put their gun-mount frame (`5164a412`) in state `46f79d30`, which
/// shows nothing; the gun versions so put their canvas top (`b8ed0265`).
pub fn part_states(db: &Layer<'_>) -> HashMap<u32, Vec<(u32, u32)>> {
    let params = Table::new(db, "OSMStateParameter");
    let (name, state) = (name_hash("Name"), 0x934a_57ed);
    let mut out: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for t in params.templates() {
        for r in params.of_template(t) {
            if let (Some(n), Some(s)) = (params.word(r, name), params.word(r, state)) {
                out.entry(t).or_default().push((n, s));
            }
        }
    }
    out
}

/// Every template's seats, by template id: each `SeatLink`'s `Name` (the
/// seat's, `seat_driver`) and `Hardpoint` (the node of the vehicle's
/// model it is at), as name hashes. Inferred: the same field names as
/// `EntranceLink`'s.
pub fn seat_links(db: &Layer<'_>) -> HashMap<u32, Vec<(u32, Option<u32>)>> {
    let links = Table::new(db, "SeatLink");
    let (name, point) = (name_hash("Name"), name_hash("Hardpoint"));
    let mut out: HashMap<u32, Vec<(u32, Option<u32>)>> = HashMap::new();
    for t in links.templates() {
        for r in links.of_template(t) {
            if let Some(n) = links.word(r, name).filter(|&n| n != 0) {
                let p = links.word(r, point).filter(|&p| p != 0);
                out.entry(t).or_default().push((n, p));
            }
        }
    }
    out
}

/// Every template's `SeatLink` records, by template id, each as every
/// field's name hash and word: what decides whether whoever sits in a
/// seat is seen (an enclosed seat, a tank's driver under his hatch) is not
/// known, so the whole record is logged to find it by.
pub fn seat_link_fields(db: &Layer<'_>) -> HashMap<u32, Vec<Vec<(u32, u32)>>> {
    let links = Table::new(db, "SeatLink");
    let fields = links.fields();
    let mut out: HashMap<u32, Vec<Vec<(u32, u32)>>> = HashMap::new();
    for t in links.templates() {
        for r in links.of_template(t) {
            let row = fields
                .iter()
                .filter_map(|&f| Some((f, links.word(r, f)?)))
                .collect();
            out.entry(t).or_default().push(row);
        }
    }
    out
}

/// How near (flat, metres) his struggle loop's pelvis must be to his first
/// clip's for the loop to share its space (Invented). In the play log of
/// 2026-12-24 the Scorpion 90's own loop is 0.1 m from it; the M113 and the
/// bank truck have none, and the tables' catch-all idle they fall back on
/// is 2.0 and 3.6 m from it.
pub const LOOP_NEAR: f32 = 1.5;
/// How near (metres) the entrance must put his first clip to where the
/// vehicle's own fit puts it to be taken (Invented).
pub const ENTRANCE_NEAR: f32 = 1.0;

/// What places a hijacked crewman's clips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrewFit {
    /// The hijack entrance's hardpoint.
    Entrance,
    /// His struggle loop's pelvis at the hatch.
    Hatch,
    /// His first clip's pelvis over the driver's seat.
    Seat,
}

/// How far the crewman's clips are moved, the vehicle's space, to have him
/// where the vehicle's own data has him. All his clips share one space,
/// which is not the vehicle's: `first` is his pelvis in the middle of his
/// first clip, `hatch` where the hatch hinges and his pelvis in his struggle
/// loop there, `seat` his pelvis as he sits in the driver's seat.
///
/// By the hatch where the loop is of the same space ([`LOOP_NEAR`]; fitted
/// to the footage on the M1A2 and the AMX30). Else by the seat, flat:
/// Inferred from a play log of 2026-12-24, where in his first clips on the
/// M113, the bank truck and the Scorpion 90 he is within 0.03 m of the seat
/// across and at its height, and off it along the vehicle only.
pub fn crew_fit(
    first: Vec3,
    hatch: Option<(Vec3, Vec3)>,
    seat: Option<Vec3>,
) -> Option<(Vec3, CrewFit)> {
    let flat = |v: Vec3| v.with_y(0.0);
    hatch
        .filter(|&(_, pelvis)| flat(pelvis - first).length() <= LOOP_NEAR)
        .map(|(hatch, pelvis)| (hatch - pelvis, CrewFit::Hatch))
        .or_else(|| seat.map(|s| (flat(s - first), CrewFit::Seat)))
}

/// Whether the crewman's place must wait for the vehicle's hatch: he has a
/// struggle loop of the vehicle's own to be fitted to it (`own_loop`), it is
/// not `known`, and the vehicle's clip that shows it has not been looked
/// through (`sought`). His place is worked out once for the whole hijack, so
/// without this a hatch known a moment late would leave him at the seat.
pub fn awaits_hatch(own_loop: bool, known: bool, sought: bool) -> bool {
    own_loop && !known && !sought
}

/// Where the origin of the crewman's clips goes, the vehicle's space: at
/// the hijack entrance's hardpoint, with its turn, when that agrees with
/// the `fit` ([`crew_fit`]) within [`ENTRANCE_NEAR`] at `first`, or there is
/// no fit; else by the fit.
///
/// From the 360 code: a hijack's start (0x822A3098) links the hijacked
/// rider to the vehicle with the entrance's id, in the table whose rows are
/// placed by their hardpoint (0x83656008). That the id leads to the
/// entrance link's `Hardpoint` is Inferred, and nobody has seen where that
/// lies on a vehicle: hence the check against the fit.
pub fn crew_frame(
    entrance: Option<(Vec3, Quat)>,
    fit: Option<(Vec3, CrewFit)>,
    first: Vec3,
) -> Option<(Mat4, CrewFit)> {
    entrance
        .map(|(at, turn)| Mat4::from_rotation_translation(turn, at))
        .filter(|m| {
            fit.is_none_or(|(by, _)| {
                (m.transform_point3(first) - (first + by)).length() <= ENTRANCE_NEAR
            })
        })
        .map(|m| (m, CrewFit::Entrance))
        .or_else(|| fit.map(|(by, how)| (Mat4::from_translation(by), how)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crewman_with_his_own_loop_waits_for_the_hatch() {
        assert!(awaits_hatch(true, false, false));
        assert!(!awaits_hatch(true, true, false), "the hatch is known");
        assert!(!awaits_hatch(true, false, true), "it has none: the seat");
        assert!(!awaits_hatch(false, false, false), "no loop: the seat");
    }

    /// A truck and an APC with no struggle loop of their own, and a tank
    /// with one, on made-up numbers of the size the play log of 2026-12-24
    /// gave: (first clip's pelvis, hatch, loop's pelvis, seated pelvis).
    const TRUCK: [Vec3; 4] = [
        Vec3::new(0.6, 1.2, 3.5),
        Vec3::new(-0.9, 1.3, 1.2),
        Vec3::new(0.0, 1.0, -0.1),
        Vec3::new(0.6, 1.2, 0.4),
    ];
    const APC: [Vec3; 4] = [
        Vec3::new(0.7, 1.9, -1.9),
        Vec3::new(0.7, 2.0, 0.8),
        Vec3::new(0.0, 1.0, -0.1),
        Vec3::new(0.7, 2.5, 1.0),
    ];
    const TANK: [Vec3; 4] = [
        Vec3::new(0.4, 1.8, -4.2),
        Vec3::new(0.4, 2.5, -2.0),
        Vec3::new(0.4, 2.5, -4.3),
        Vec3::new(0.4, 2.5, -1.7),
    ];

    #[test]
    fn a_hijacked_crewman_plays_at_his_seat_on_every_kind_of_vehicle() {
        for ([first, hatch, pelvis, seat], how) in [
            (TRUCK, CrewFit::Seat),
            (APC, CrewFit::Seat),
            (TANK, CrewFit::Hatch),
        ] {
            let fit = crew_fit(first, Some((hatch, pelvis)), Some(seat));
            let (m, by) = crew_frame(None, fit, first).unwrap();
            assert_eq!(by, how);
            let off = (m.transform_point3(first) - seat).with_y(0.0);
            // Before, moved by the catch-all idle: 4.6 m off on the truck,
            // 1.9 m on the APC.
            assert!(off.length() < 0.5, "{how:?}: {off}");
        }
    }

    #[test]
    fn the_hijack_entrance_places_him_when_it_agrees_with_his_seat() {
        let [first, hatch, pelvis, seat] = APC;
        let fit = crew_fit(first, Some((hatch, pelvis)), Some(seat));
        // In front of the hull, on the ground: his clips' origin.
        let bow = (Vec3::new(0.0, 0.0, 2.7), Quat::IDENTITY);
        let (m, how) = crew_frame(Some(bow), fit, first).unwrap();
        assert_eq!((how, m), (CrewFit::Entrance, Mat4::from_translation(bow.0)));
        // Turned about, or at the side door, it is not where he is.
        let turned = (bow.0, Quat::from_rotation_y(std::f32::consts::PI));
        let side = (Vec3::new(1.9, 0.0, 1.0), Quat::IDENTITY);
        for e in [turned, side] {
            assert_eq!(crew_frame(Some(e), fit, first).unwrap().1, CrewFit::Seat);
        }
        // Alone, it is all there is.
        assert_eq!(
            crew_frame(Some(side), None, first).unwrap().1,
            CrewFit::Entrance
        );
        assert_eq!(crew_frame(None, None, first), None);
    }

    #[test]
    fn the_entrance_fields_have_names() {
        for (name, key) in [
            ("HijackScript", SCRIPT),
            ("DoorName", POINT),
            ("UseDistance", RADIUS),
            ("bHijackOnly", FLAG),
        ] {
            assert_eq!(name_hash(name), key, "{name}");
        }
    }

    #[test]
    fn the_hijack_scripts_and_points_are_name_hashes() {
        // As round H2 read them off the M1A2's and UH-1's entrances.
        for (name, key) in [("hijack_m1a2", 0xa41a_ca7f), ("hijack_huey", 0xa370_3797)] {
            assert_eq!(name_hash(name), key, "{name}");
        }
    }
}
