//! Which of a vehicle's seats she rides in, and what she does there.
//!
//! The use key picks an entrance ([`crate::game`]'s `entrance_pick`); this
//! module seats her by it:
//! - From the 360 code: the seat is the first free one she may use that
//!   the entrance leads to (0x8229A1C8); with none, and the entrance not
//!   hijack-only, the first hijackable one it leads to whose rider is of
//!   another faction than hers (0x8229A3C0, 0x82251E68). Every rider the
//!   alpha seats is of another faction than her PMC, so any rider of such
//!   a seat is taken out of it.
//! - From the scripts (hero.lua's `EnterPassengerCallback`, run whenever
//!   she sits down in a passenger's or gunner's seat): she moves over to
//!   the driver's seat along a `SeatToSeat` link, in a car or truck once
//!   its driver is put out, or in anything nobody drives; never from a
//!   gunner's seat with a friend or nobody at the wheel
//!   ([`m2_engine::seats::slide_over`]).
//! - From the data: a seat's role is its `SeatParameters`' (driver,
//!   gunner, else passenger); a gunner fires the vehicle's weapons of her
//!   seat (`VehicleArmament`'s seat), a passenger rides.
//! - From the 360 code: no key moves her to another seat. In a vehicle
//!   its input (0x8242E7A0) sends only an exit on Y (the action button,
//!   held off by the player's exit lock +0x44E and a refusal timer,
//!   0x8242FA70); the d-pad's up and down show the HUD's counters, Back
//!   the PDA. Seat moves (request 8 on the vehicle queue 0x831C2498, run
//!   by 0x822A6FF0) come only from the AI (0x822D2E80, 0x82470CB8) and
//!   the scripts' `Vehicle.TransferToSeat` (hero.lua's slide-over). She
//!   reaches a gunner's seat by its own entrance, by a script, or not
//!   at all.
//! - Invented: in a gunner's or passenger's seat the vehicle stops (the
//!   alpha's riders don't drive it on). A rider of a seat she takes or
//!   slides into is put out at once (the 360 waits for them to get out).

use m2_engine::seats::{self, DriverRider, Role, SlideOver, VehicleSeats};

use crate::hijack::seat_hash;
use crate::npc::{People, faction_of};

/// A vehicle's seats as she gets in and moves about them: its template's
/// seat data and who rides which seat (`seat_driver`, `Guerilla Soldier`).
#[derive(Clone, Copy)]
pub struct Ride<'a> {
    pub seating: Option<&'a VehicleSeats>,
    pub crew: &'a [(String, String)],
}

impl<'a> Ride<'a> {
    pub fn of(v: &'a crate::scene::ParkedVehicle) -> Self {
        Self {
            seating: v.spec.seating.as_deref(),
            crew: &v.crew,
        }
    }

    /// Who rides the seat named `name`: their template.
    pub fn rider(&self, name: u32) -> Option<&'a str> {
        self.crew
            .iter()
            .find(|(seat, _)| seat_hash(seat) == name)
            .map(|(_, who)| who.as_str())
    }

    /// Whether seat `name` is the driver's.
    pub fn drives(&self, name: u32) -> bool {
        match self.seating.and_then(|s| Some(&s.seats[s.seat(name)?])) {
            Some(s) => s.role() == Role::Driver,
            None => name == m2_assets::name_hash("seat_driver"),
        }
    }

    /// The role of seat `seat` (`None`, or without seat data: the
    /// driver's).
    pub fn role(&self, seat: Option<u32>) -> Role {
        seat.and_then(|n| {
            let s = self.seating?;
            Some(s.seats[s.seat(n)?].role())
        })
        .unwrap_or(Role::Driver)
    }
}

/// Where she sits getting into a vehicle, and whose seats she empties.
#[derive(Clone, Debug, PartialEq)]
pub struct Boarding {
    /// Her seat's `SeatLink` name; `None` for a vehicle without seat data,
    /// whose driver's seat she takes (the beta's rule).
    pub seat: Option<u32>,
    pub role: Role,
    /// The seats (`SeatLink` names) whose riders are put out; `None` for
    /// the driver's seat of a vehicle without seat data.
    pub out: Vec<Option<u32>>,
    /// The seat she sat down in first, when she then slid over.
    pub slid_from: Option<u32>,
    /// Why she did not slide over, as hero.lua prints it.
    pub stayed: Option<&'static str>,
}

/// Whether labels `labels` (a vehicle template's) hold `Car` or `Truck`
/// (`Object.HasLabel`).
pub fn car_or_truck(labels: &[u32]) -> bool {
    ["Car", "Truck"]
        .iter()
        .any(|l| labels.contains(&m2_assets::name_hash(l)))
}

/// The seat entrance `entrance` of `ride` would give a prisoner she
/// carries, if one is free: from the 360 code, `Player_PickUseAction`
/// (0x82432F68) offers `StowHvt` only where `Entrance_FreeSeat`
/// (0x822A6A90) finds one, and a held seat is never taken from its rider
/// for it. Its seat's name; `None` without one free (or without seat
/// data). Not ported: a slotless seat counts only when flagged 0x200000.
pub fn stow_seat(ride: Ride<'_>, entrance: Option<u32>) -> Option<u32> {
    let s = ride.seating?;
    let taken = |i: usize| ride.rider(s.seats[i].name).is_some();
    let i = seats::seat_for_entrance(&s.seats, entrance?, taken)?;
    Some(s.seats[i].name)
}

/// Where she sits getting into `ride` by `entrance` (`None`: a vehicle
/// without entrance data), as the module's rules have it; `None` if the
/// entrance gives her no seat. `car_or_truck` as [`car_or_truck`]; `people`
/// say whether a driver's faction is hostile to her.
pub fn board(
    ride: Ride<'_>,
    entrance: Option<u32>,
    car_or_truck: bool,
    people: &People,
) -> Option<Boarding> {
    let (Some(e), Some(s)) = (entrance, ride.seating) else {
        return Some(Boarding {
            seat: None,
            role: Role::Driver,
            out: vec![None],
            slid_from: None,
            stayed: None,
        });
    };
    let taken = |i: usize| ride.rider(s.seats[i].name).is_some();
    let params = s.entrance(e).map(|e| e.params).unwrap_or_default();
    let mut out = Vec::new();
    let seat = match seats::seat_for_entrance(&s.seats, e, taken) {
        Some(i) => i,
        None if !params.hijack_only => {
            let i = seats::hijack_seat(&s.seats, e, taken)?;
            out.push(Some(s.seats[i].name));
            i
        }
        None => return None,
    };
    let mut b = Boarding {
        seat: Some(s.seats[seat].name),
        role: s.seats[seat].role(),
        out,
        slid_from: None,
        stayed: None,
    };
    if b.role == Role::Driver {
        hostile_riders_get_out(ride, people, &mut b);
        return Some(b);
    }
    let driver = s
        .driver()
        .and_then(|d| ride.rider(s.seats[d].name))
        .map(|who| DriverRider {
            player: false,
            // Neutral (civilians, a faction at peace with her) counts as
            // friendly: `Ai.GetRelation` >= 0.
            friendly: faction_of(who).is_none_or(|f| !people.fights_for(f)),
        });
    match seats::slide_over(&s.seats, seat, car_or_truck, driver, params.ladder) {
        SlideOver::Slide { to, driver_out } => {
            if driver_out {
                b.out.push(Some(s.seats[to].name));
            }
            b.slid_from = b.seat;
            b.seat = Some(s.seats[to].name);
            b.role = s.seats[to].role();
        }
        SlideOver::Stay(why) => b.stayed = Some(why),
    }
    hostile_riders_get_out(ride, people, &mut b);
    Some(b)
}

/// Why [`board`] gives her no seat by `entrance`, for the log: each seat
/// with a row for that entrance and what bars it, or that none has one.
pub fn no_seat(ride: Ride<'_>, entrance: Option<u32>) -> String {
    let (Some(e), Some(s)) = (entrance, ride.seating) else {
        return "no seat data".to_owned();
    };
    let rows: Vec<String> = s
        .seats
        .iter()
        .filter_map(|x| {
            let row = x.rows.iter().find(|r| r.link_name == e)?;
            Some(format!(
                "seat {:08x} ({:?}): enter {}, usable {}, hijackable {}, rider {:?}",
                x.name,
                x.role(),
                row.can_enter,
                x.player_use,
                x.hijackable,
                ride.rider(x.name)
            ))
        })
        .collect();
    if rows.is_empty() {
        format!("none of its {} seats has a row for it", s.seats.len())
    } else {
        rows.join("; ")
    }
}

/// The seats (`SeatLink` names) of `ride` whose riders get out of it with
/// her aboard: from the 360 code (`Mind_RefreshVehicleState` 0x822D8F10,
/// each think), a passenger or a gunner (mind states 6 and 7) with a
/// hostile boarder (0x822C2560) takes goal `exit` (0x1D) at priority 9.0
/// and holds the boarder's percept for 3 s. Here those of a faction that
/// fights her. Drivers aren't among them: whoever has the wheel is
/// hijacked, not left to get out.
pub fn foes_aboard(ride: Ride<'_>, people: &People) -> Vec<u32> {
    ride.crew
        .iter()
        .filter(|(_, who)| faction_of(who).is_some_and(|f| people.fights_for(f)))
        .map(|(seat, _)| (seat, seat_hash(seat)))
        .filter(|&(seat, name)| !seat.to_ascii_lowercase().contains("driver") && !ride.drives(name))
        .map(|(_, name)| name)
        .collect()
}

/// [`foes_aboard`], put out as she sits down (the crew keeps no minds;
/// inferred: the 9.0 `exit` beats whatever else a rider holds, so they get
/// out at once).
fn hostile_riders_get_out(ride: Ride<'_>, people: &People, b: &mut Boarding) {
    for seat in foes_aboard(ride, people) {
        if Some(seat) != b.seat && !b.out.contains(&Some(seat)) {
            b.out.push(Some(seat));
        }
    }
}

/// The seats `out` she empties taking `ride`, of guid `guid`: those whose
/// riders are the game's to put out, and those the scripts sat someone of
/// theirs in (`script_seats`: vehicle guid, seat), whom the mission brings
/// out as the person the scripts know ([`crate::mission::bring_out`]). A
/// driver is always the game's.
pub fn split_script_seats(
    ride: Ride<'_>,
    guid: Option<u32>,
    script_seats: &std::collections::HashSet<(u32, u32)>,
    out: Vec<Option<u32>>,
) -> (Vec<Option<u32>>, Vec<u32>) {
    let theirs = |seat: &Option<u32>| {
        guid.zip(*seat)
            .is_some_and(|at| script_seats.contains(&at) && !ride.drives(at.1))
    };
    let (scripts, ours): (Vec<_>, Vec<_>) = out.into_iter().partition(theirs);
    (ours, scripts.into_iter().flatten().collect())
}

/// Whether getting into `ride` by `entrance` as `b`, she opens a door and
/// pulls out who sits behind it: her own `Hijack` line is then due
/// ([`crate::game::Game::car_remark_due`]). Asked before the seat is
/// emptied.
///
/// From the 360 code (0x8229F440): with a rider in the seat the entrance
/// gives her, she opens the entrance's `DoorName` if the vehicle has such a
/// `Door` that is not open or gone (0x8229DD28), and only then speaks;
/// with no door in the way (a motorbike) the rider is pulled off at once
/// (0x822A3490) and he alone speaks. Those who get out of other seats
/// by themselves don't count. Not ported: a door already open or gone.
/// Inferred: without seat data, a driver put out counts.
pub fn taken_through_door(ride: Ride<'_>, entrance: Option<u32>, b: &Boarding) -> bool {
    let (Some(e), Some(s)) = (entrance, ride.seating) else {
        return b.out.contains(&None)
            && (ride.crew.iter()).any(|(seat, _)| seat.to_ascii_lowercase().contains("driver"));
    };
    let first = b.slid_from.or(b.seat);
    let taken = b.out.contains(&first) && first.is_some_and(|f| ride.rider(f).is_some());
    let door = s.entrance(e).and_then(|e| e.params.door);
    taken && door.is_some_and(|name| s.doors.iter().any(|d| d.name == name))
}

/// Whether getting into `ride` by `entrance` only puts her aboard: the
/// entrance's `EntranceParameters` `bBoarding` (bit 30 of the record's
/// +0x18 flags, read at 0x823F1CA0). From the 360 code: once she is
/// seated by one (0x822A0C30), 0x822A0760 answers so and she is put
/// straight back out of the seat by its exit (0x822A1280, the seat's
/// first `CanExit` entrance, 0x8229C190), and the vehicle's entered
/// broadcast is skipped (0x822A0958). The Piranha's water entrances
/// (`7d95b1fe`, `1de04f90`) are such: they give its boarding seats
/// (`Vehicle Seat (Boarding) (ML)`/`(MR)`), out onto its deck.
pub fn boards_onto_deck(ride: Ride<'_>, entrance: Option<u32>) -> bool {
    entrance
        .and_then(|e| ride.seating?.entrance(e))
        .is_some_and(|e| e.params.boarding)
}

/// Puts the riders of `seats` out of `crew` (`None`: any driver's seat;
/// the crew forgets them: playtest 4, no car could be taken from traffic).
/// The templates of those put out.
pub fn empty_seats(crew: &mut Vec<(String, String)>, seats: &[Option<u32>]) -> Vec<String> {
    let goes = |seat: &str| {
        seats.iter().any(|s| match s {
            Some(name) => seat_hash(seat) == *name,
            None => seat.to_ascii_lowercase().contains("driver"),
        })
    };
    let (out, kept) = std::mem::take(crew)
        .into_iter()
        .partition(|(seat, _)| goes(seat));
    *crew = kept;
    out.into_iter().map(|(_, who)| who).collect()
}

/// The index among a vehicle's armed seats (`armed`,
/// [`crate::combat::armed_seats`], the driver's first) that a rider of
/// seat `seat` fires from: 0 for the driver, the seat's own for a gunner
/// whose seat has weapons, else none ([`crate::combat::NO_GUN`]).
pub fn armed_index(ride: Ride<'_>, seat: Option<u32>, armed: &[u32]) -> usize {
    match ride.role(seat) {
        Role::Driver => 0,
        Role::Gunner => seat
            .and_then(|n| armed.iter().position(|&s| s == n))
            .unwrap_or(crate::combat::NO_GUN),
        Role::Passenger => crate::combat::NO_GUN,
    }
}

/// The turret camera of the seat she rides (`None`: the driver's), if its
/// vehicle has one for it ([`m2_engine::seats::SeatCamera`]).
pub fn seat_camera(ride: Ride<'_>, seat: Option<u32>) -> Option<m2_engine::seats::SeatCamera> {
    let s = ride.seating?;
    let i = match seat {
        Some(n) => s.seat(n)?,
        None => s.driver()?,
    };
    s.seats[i].camera
}

/// The yaw and pitch (up positive) seat camera `camera`'s limits are
/// about, on a vehicle of `spec` at world transform `at`: its turret
/// node's rest frame on the vehicle
/// ([`m2_engine::vehicle::VehicleSpec::camera_base`],
/// [`m2_engine::pad_camera::turret_base`]), or the vehicle's own frame
/// when the record or node is missing.
pub fn seat_camera_base(
    spec: &m2_engine::vehicle::VehicleSpec,
    camera: &m2_engine::seats::SeatCamera,
    at: m2_math::glam::Mat4,
) -> (f32, f32) {
    let node = camera.turret.and_then(|t| spec.camera_base(t));
    m2_engine::pad_camera::turret_base(node.map_or(at, |n| at * n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::name_hash;
    use m2_engine::seats::{Entrance, EntranceParams, EntranceToSeatRow, Seat};

    fn seat(name: &str, entrance: &str, driver: bool, gunner: bool, links: &[&str]) -> Seat {
        Seat {
            name: name_hash(name),
            hardpoint: None,
            driver,
            gunner,
            hijackable: !gunner,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: 5.0,
            die_action: Default::default(),
            rows: vec![EntranceToSeatRow {
                link_name: name_hash(entrance),
                can_enter: true,
                can_exit: true,
            }],
            links: links.iter().map(|l| name_hash(l)).collect(),
            turret: None,
            flags: Default::default(),
            camera: None,
        }
    }

    /// The M151 .50 Cal's seats and entrances (round 1's data listing:
    /// the front right seat links over to the driver's, the rear gunner's
    /// links nowhere and isn't hijackable).
    fn m151() -> VehicleSeats {
        let seats = vec![
            seat(
                "seat_front_right",
                "entrance_front_right",
                false,
                false,
                &["seat_driver"],
            ),
            seat(
                "seat_gunner_rearcenter",
                "entrance_gunner",
                false,
                true,
                &[],
            ),
            seat("seat_driver", "entrance_driver", true, false, &[]),
        ];
        let entrances = ["entrance_front_right", "entrance_gunner", "entrance_driver"]
            .iter()
            .map(|e| Entrance {
                name: name_hash(e),
                hardpoint: None,
                params: EntranceParams::default(),
            })
            .collect();
        VehicleSeats {
            seats,
            entrances,
            turrets: Vec::new(),
            couplings: Vec::new(),
            doors: Vec::new(),
        }
    }

    fn crew(riders: &[(&str, &str)]) -> Vec<(String, String)> {
        riders
            .iter()
            .map(|&(s, w)| (s.to_owned(), w.to_owned()))
            .collect()
    }

    fn hostile_vz() -> People {
        let mut p = People::default();
        p.set_hostile(["Vza"].into_iter().collect());
        p
    }

    fn enter(s: &VehicleSeats, riders: &[(String, String)], e: &str) -> Option<Boarding> {
        let ride = Ride {
            seating: Some(s),
            crew: riders,
        };
        board(ride, Some(name_hash(e)), true, &hostile_vz())
    }

    // A bike's right side leads to the pillion's seat, linked over to the
    // rider's (hero.lua): she drives, got on by either side. Barred to her
    // it gives no seat, and the log says why.
    #[test]
    fn a_two_sided_bike_seats_her_from_either_side() {
        let mut s = VehicleSeats {
            seats: vec![
                seat("seat_driver", "entrance_driver", true, false, &[]),
                seat(
                    "seat_passenger",
                    "entrance_passenger_b",
                    false,
                    false,
                    &["seat_driver"],
                ),
            ],
            ..Default::default()
        };
        let on = |s: &VehicleSeats, e: &str| {
            let ride = Ride {
                seating: Some(s),
                crew: &[],
            };
            board(ride, Some(name_hash(e)), false, &hostile_vz())
        };
        for side in ["entrance_driver", "entrance_passenger_b"] {
            let b = on(&s, side).unwrap();
            assert_eq!(b.seat, Some(name_hash("seat_driver")), "{side}");
            assert_eq!(b.role, Role::Driver);
        }
        s.seats[1].player_use = false;
        assert_eq!(on(&s, "entrance_passenger_b"), None);
        let ride = Ride {
            seating: Some(&s),
            crew: &[],
        };
        let why = |e: &str| no_seat(ride, Some(name_hash(e)));
        assert!(why("entrance_passenger_b").contains("usable false"));
        assert_eq!(why("exit_driver"), "none of its 2 seats has a row for it");
    }

    // Only a `bBoarding` entrance puts her aboard to be put out on deck.
    #[test]
    fn a_boarding_entrance_puts_her_aboard_not_in_its_seat() {
        let mut s = m151();
        s.entrances[1].params.boarding = true;
        let ride = Ride {
            seating: Some(&s),
            crew: &[],
        };
        assert!(boards_onto_deck(ride, Some(name_hash("entrance_gunner"))));
        assert!(!boards_onto_deck(ride, Some(name_hash("entrance_driver"))));
        assert!(!boards_onto_deck(ride, None));
    }

    #[test]
    fn at_the_passenger_door_of_an_empty_jeep_she_slides_over_to_drive() {
        let b = enter(&m151(), &[], "entrance_front_right").unwrap();
        assert_eq!(b.seat, Some(name_hash("seat_driver")));
        assert_eq!(b.slid_from, Some(name_hash("seat_front_right")));
        assert_eq!(b.role, Role::Driver);
        assert!(b.out.is_empty());
    }

    #[test]
    fn at_the_gunners_seat_she_mans_the_gun() {
        let b = enter(&m151(), &[], "entrance_gunner").unwrap();
        assert_eq!(b.seat, Some(name_hash("seat_gunner_rearcenter")));
        assert_eq!(b.role, Role::Gunner);
        assert_eq!(
            b.stayed,
            Some("Transfer aborted - In gunner seat w/o driver")
        );
        // A friend at the wheel stays there and drives her.
        let friend = crew(&[("seat_driver", "Guerilla Soldier")]);
        let b = enter(&m151(), &friend, "entrance_gunner").unwrap();
        assert_eq!(b.role, Role::Gunner);
        assert!(b.out.is_empty());
    }

    #[test]
    fn a_foe_at_the_wheel_is_put_out_when_she_slides_over() {
        let foe = crew(&[("seat_driver", "VZ Soldier")]);
        let b = enter(&m151(), &foe, "entrance_front_right").unwrap();
        assert_eq!(b.seat, Some(name_hash("seat_driver")));
        assert_eq!(b.out, [Some(name_hash("seat_driver"))]);
        // Through the driver's door, the driver is hijacked.
        let b = enter(&m151(), &foe, "entrance_driver").unwrap();
        assert_eq!(b.seat, Some(name_hash("seat_driver")));
        assert_eq!(b.out, [Some(name_hash("seat_driver"))]);
        assert_eq!(b.slid_from, None);
    }

    // 0x8229F440, 0x8229DD28: her own line comes of a door she opens on
    // someone; not of an empty seat, nor of a seat with no door.
    #[test]
    fn she_speaks_of_a_ride_taken_only_through_a_door_with_someone_behind() {
        let mut s = m151();
        let foe = crew(&[("seat_driver", "VZ Soldier")]);
        let taken = |s: &VehicleSeats, riders: &[(String, String)], e: &str| {
            let b = enter(s, riders, e).unwrap();
            let ride = Ride {
                seating: Some(s),
                crew: riders,
            };
            taken_through_door(ride, Some(name_hash(e)), &b)
        };
        // No door, as on a motorbike.
        assert!(!taken(&s, &foe, "entrance_driver"));
        for e in &mut s.entrances {
            e.params.door = Some(7);
        }
        // The entrance names one the vehicle doesn't have.
        assert!(!taken(&s, &foe, "entrance_driver"));
        s.doors.push(m2_engine::vehicle_door::Door {
            name: 7,
            kind: 0,
            bone: 1,
            axis: m2_math::glam::Vec3::Y,
            open_angle: 1.0,
            time_to_open: 0.3,
            time_to_close: 0.3,
            start_open: false,
        });
        assert!(taken(&s, &foe, "entrance_driver"));
        assert!(!taken(&s, &[], "entrance_driver"), "empty");
        // Into the empty seat beside him: he is put out as she slides over.
        assert!(!taken(&s, &foe, "entrance_front_right"));
    }

    // 0x822D8F10: a passenger or gunner with a hostile boarder takes the
    // `exit` goal at 9.0. She takes the wheel from a VZ driver: the VZ
    // gunner and passenger get out too; a friend at the gun stays.
    #[test]
    fn foes_aboard_get_out_when_she_boards() {
        let foes = crew(&[
            ("seat_driver", "VZ Soldier"),
            ("seat_gunner_rearcenter", "VZ Soldier"),
            ("seat_front_right", "VZ Soldier"),
        ]);
        let b = enter(&m151(), &foes, "entrance_driver").unwrap();
        let mut out = b.out.clone();
        out.sort_unstable();
        let mut all = vec![
            Some(name_hash("seat_driver")),
            Some(name_hash("seat_gunner_rearcenter")),
            Some(name_hash("seat_front_right")),
        ];
        all.sort_unstable();
        assert_eq!(out, all);
        let mixed = crew(&[
            ("seat_driver", "VZ Soldier"),
            ("seat_gunner_rearcenter", "Guerilla Soldier"),
        ]);
        let b = enter(&m151(), &mixed, "entrance_driver").unwrap();
        assert_eq!(b.out, [Some(name_hash("seat_driver"))]);
    }

    // Whom she empties a vehicle of: the scripts' own riders are left to
    // the mission, but not a driver, nor one aboard another vehicle.
    #[test]
    fn the_scripts_own_riders_are_theirs_to_bring_out() {
        let riders = crew(&[("seat_driver", "VZ Soldier")]);
        let ride = Ride {
            seating: None,
            crew: &riders,
        };
        let [driver, gunner, rear] =
            ["seat_driver", "47c8bcd3", "seat_rear_left"].map(crate::hijack::seat_hash);
        let theirs = [(80, driver), (80, gunner), (81, rear)]
            .into_iter()
            .collect();
        let out = vec![None, Some(driver), Some(gunner), Some(rear)];
        let (ours, scripts) = split_script_seats(ride, Some(80), &theirs, out.clone());
        assert_eq!(ours, [None, Some(driver), Some(rear)]);
        assert_eq!(scripts, [gunner]);
        // Traffic, unknown to the scripts.
        let none = split_script_seats(ride, None, &theirs, out.clone());
        assert_eq!(none, (out, vec![]));
    }

    // OilCon002's bank truck: its gunner's seat has a name nobody knows,
    // so the crew has it in hex. He is found in it and gets out.
    #[test]
    fn a_foe_in_a_seat_known_by_its_hash_gets_out_too() {
        let mut s = m151();
        s.seats[1].name = 0x47c8_bcd3;
        let mut foes = crew(&[("seat_driver", "VZ Soldier"), ("47c8bcd3", "VZ Heavy")]);
        let ride = Ride {
            seating: Some(&s),
            crew: &foes,
        };
        assert_eq!(ride.rider(0x47c8_bcd3), Some("VZ Heavy"));
        assert_eq!(foes_aboard(ride, &hostile_vz()), [0x47c8_bcd3]);
        let b = enter(&s, &foes, "entrance_driver").unwrap();
        assert!(b.out.contains(&Some(0x47c8_bcd3)), "{:?}", b.out);
        assert_eq!(empty_seats(&mut foes, &b.out).len(), 2);
        assert!(foes.is_empty());
    }

    // A prisoner is stowed only in a seat no one holds (`Entrance_FreeSeat`
    // 0x822A6A90): never a hijack, and not without seat data.
    #[test]
    fn a_prisoner_is_stowed_only_in_a_free_seat() {
        let stow = |riders: &[(String, String)], e: &str| {
            let s = m151();
            stow_seat(
                Ride {
                    seating: Some(&s),
                    crew: riders,
                },
                Some(name_hash(e)),
            )
        };
        assert_eq!(
            stow(&[], "entrance_gunner"),
            Some(name_hash("seat_gunner_rearcenter"))
        );
        let gunner = crew(&[("seat_gunner_rearcenter", "VZ Soldier")]);
        assert_eq!(stow(&gunner, "entrance_gunner"), None);
        // Her way in would put the foe out; a prisoner's isn't.
        let foe = crew(&[("seat_driver", "VZ Soldier")]);
        assert!(enter(&m151(), &foe, "entrance_driver").is_some());
        assert_eq!(stow(&foe, "entrance_driver"), None);
        let bare = Ride {
            seating: None,
            crew: &[],
        };
        assert_eq!(stow_seat(bare, None), None);
    }

    #[test]
    fn a_crewed_gunners_seat_is_no_way_in() {
        let gunner = crew(&[("seat_gunner_rearcenter", "VZ Soldier")]);
        assert_eq!(enter(&m151(), &gunner, "entrance_gunner"), None);
    }

    #[test]
    fn without_seat_data_she_takes_the_drivers_seat() {
        let mut riders = crew(&[
            ("seat_driver", "VZ Soldier"),
            ("seat_front_right", "VZ Soldier"),
        ]);
        let ride = Ride {
            seating: None,
            crew: &riders,
        };
        let b = board(ride, None, true, &hostile_vz()).unwrap();
        assert_eq!((b.seat, b.role), (None, Role::Driver));
        assert_eq!(empty_seats(&mut riders, &b.out), ["VZ Soldier"]);
        assert_eq!(riders.len(), 1);
    }

    #[test]
    fn a_passenger_has_no_gun() {
        let s = VehicleSeats {
            seats: vec![
                seat("seat_driver", "entrance_driver", true, false, &[]),
                seat("seat_rear", "entrance_rear", false, false, &["seat_driver"]),
            ],
            entrances: Vec::new(),
            turrets: Vec::new(),
            couplings: Vec::new(),
            doors: Vec::new(),
        };
        let ride = Ride {
            seating: Some(&s),
            crew: &[],
        };
        let rear = Some(name_hash("seat_rear"));
        let armed = [name_hash("seat_driver")];
        assert_eq!(ride.role(rear), Role::Passenger);
        assert_eq!(armed_index(ride, rear, &armed), crate::combat::NO_GUN);
        assert_eq!(armed_index(ride, None, &armed), 0);
    }

    #[test]
    fn her_seat_s_turret_camera_is_its_own_record() {
        let cam = m2_engine::seats::SeatCamera {
            yaw_speed: 2.0,
            pitch_speed: 1.8,
            yaw: (-1.25, 1.25),
            pitch: (-0.19, 0.85),
            yaw_keep: [0.95, 0.91],
            pitch_keep: [0.97, 0.9],
            turret: None,
        };
        let mut gunner = seat("seat_gunner", "entrance_rear", false, true, &[]);
        gunner.camera = Some(cam);
        let s = VehicleSeats {
            seats: vec![
                seat("seat_driver", "entrance_driver", true, false, &[]),
                gunner,
            ],
            ..Default::default()
        };
        let ride = Ride {
            seating: Some(&s),
            crew: &[],
        };
        assert_eq!(seat_camera(ride, Some(name_hash("seat_gunner"))), Some(cam));
        // The driver's seat (`None`) has none here.
        assert_eq!(seat_camera(ride, None), None);
    }

    #[test]
    fn cars_and_trucks_are_known_by_their_labels() {
        assert!(car_or_truck(&[name_hash("Vehicle"), name_hash("Car")]));
        assert!(car_or_truck(&[name_hash("Truck")]));
        assert!(!car_or_truck(&[name_hash("Tank")]));
    }
}
