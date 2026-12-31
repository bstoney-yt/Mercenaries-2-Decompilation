//! Where a vehicle's driver sits and gets out, from its template's seat
//! data rather than from fixed model markers.
//!
//! A vehicle template links its seats (`SeatLink`: the seat's template,
//! the `Hardpoint` node it sits at and its `Name`, `seat_driver`) and its
//! entrances (`EntranceLink`: the entrance's template, `Hardpoint` and
//! `Name`). A seat's template says what the seat is (`SeatParameters`,
//! `bIsDriverSeat`) and through which entrances it is got in and out
//! (`EntranceToSeat`: `EntranceLinkName`, `CanEnter`, `CanExit`).
//!
//! Provenance:
//! - From the 360 code: the driver's seat is the first `SeatLink` of the
//!   vehicle whose seat template has `bIsDriverSeat` (0x8229C800, the
//!   `GetSeatByType "d"` native's search); a seat is got out of through the
//!   first `EntranceToSeat` row of its template with `CanExit` that names one
//!   of the vehicle's `EntranceLink`s (0x8229C190, used by every exit).
//!   The component and field names are the exe's reflection strings
//!   (0x823F1988 to 0x823F1FF8).
//! - From samples: on every car and truck read, `seat_driver` sits at node
//!   `d721fc8c` (model x +0.42 on the 68 Valiant) and is got out of through
//!   `entrance_driver` at node `8869e876`, whose `EntranceDirection` is
//!   Left. The beta's former fixed markers (`d6ebe292`, `688c4858`) are
//!   `seat_front_right` and `entrance_front_right` (direction Right).
//! - From the beta's own render (round PR3): traffic drivers drawn at the
//!   data's `seat_driver` hardpoint sit on the car's left, behind the wheel.
//!
//! Getting in and out ([`VehicleSeats`], round seat-entrance):
//! - From the 360 code: the entrances she may use are gathered each tick
//!   (0x82440F30, called last by the player controller's update 0x824386F0)
//!   from every entrance whose `UseDistance` is above 0 (0x823FEC00 files
//!   only those), of a vehicle not destroyed, in front of the camera
//!   (`aim · (entrance − camera) > 0`) and nearer her than `UseDistance` +
//!   1 m ([`SEARCH_PAD`]), at most 16 ([`LIST_CAP`]); a hijack-only one only
//!   while a script has turned it on. Of those, 0x82299E48 takes the nearest
//!   ([`pick`]); its seat is the first in `SeatLink` order she may use,
//!   free, with a `CanEnter` row for that entrance (0x8229A1C8,
//!   [`seat_for_entrance`]). On getting out, 0x822A2B60 chooses how
//!   ([`exit_kind`]); a ditch or toss puts her at the exit entrance's
//!   hardpoint (0x822A1B70) and pushes her off ([`ditch_velocity`]).
//! - From samples (round seat-turrets): a seat's template names the turret
//!   its rider aims (`ControllerTurret` `TurretName`), one of the vehicle
//!   template's `Turret` records ([`TurretRecord`]). Of 727 such links, 637
//!   name a record on their own vehicle: 453 gunners', 180 drivers', 4
//!   passengers'. The field names are the exe's reflection strings
//!   (`ControllerTurret` 0x823F1368, `Turret` 0x823EC738).
//! - Invented: where an animated exit ends. The exit clip is played from
//!   the entrance (0x822A2298) and its end is not read; the alpha, which
//!   plays no clip, puts her at that entrance's hardpoint as a ditch does.

use std::collections::HashMap;

use m2_assets::layer::Layer;
use m2_assets::name_hash;
use m2_math::glam::Vec3;

use crate::tuning::Table;

/// `SeatLink`'s and `EntranceLink`'s field naming the linked template (the
/// same key as `PhysicalLink`'s link field; its name is unknown).
const LINK: u32 = 0x5470_4554;

/// Where a vehicle template's driver sits and gets out, as node name hashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverPoints {
    /// The driver seat's `SeatLink` `Hardpoint`.
    pub seat: u32,
    /// The `Hardpoint` of the entrance the driver gets out through, when the
    /// data gives one.
    pub door: Option<u32>,
}

/// One `SeatLink` of a vehicle template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatLinkRow {
    pub seat_template: u32,
    pub hardpoint: Option<u32>,
}

/// One `EntranceToSeat` row of a seat template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntranceToSeatRow {
    pub link_name: u32,
    pub can_enter: bool,
    pub can_exit: bool,
}

/// The driver's points of one vehicle: the first seat (in `SeatLink` order)
/// whose template is a driver's seat and gives a hardpoint, and of that
/// seat's `EntranceToSeat` rows the first with `CanExit` naming one of the
/// vehicle's entrances (`entrances`: each `EntranceLink`'s name and
/// hardpoint). `None` when no seat is a driver's.
///
/// A name the vehicle's `EntranceLink` records give twice is at the last
/// record's hardpoint, as the 360's table keeps it ([`links_of`]). From
/// samples: the Valiant's and the Pony's records read `entrance_driver`
/// first at the front right door node `688c4858`, then at `8869e876`, the
/// side its `EntranceDirection` Left and the on-screen driver are on.
pub fn choose(
    seats: &[SeatLinkRow],
    is_driver: impl Fn(u32) -> bool,
    entrances_of: impl Fn(u32) -> Vec<EntranceToSeatRow>,
    entrances: &[(u32, Option<u32>)],
) -> Option<DriverPoints> {
    let seat = seats.iter().find(|s| is_driver(s.seat_template))?;
    let door = entrances_of(seat.seat_template)
        .iter()
        .filter(|row| row.can_exit)
        .find_map(|row| {
            entrances
                .iter()
                .rev()
                .find(|(name, _)| *name == row.link_name)
        })
        .and_then(|(_, hardpoint)| *hardpoint);
    Some(DriverPoints {
        seat: seat.hardpoint?,
        door,
    })
}

/// A `SeatLink` or `EntranceLink` of a vehicle template as the 360's table
/// holds it ([`links_of`]).
pub(crate) struct Link {
    pub name: u32,
    /// The seat's or the entrance's template.
    pub template: Option<u32>,
    pub hardpoint: Option<u32>,
}

/// Vehicle template `vehicle`'s links in `table` (`SeatLink` or
/// `EntranceLink`), one a name.
///
/// From the 360 code: both tables are keyed (made with flags 3 by
/// 0x829089A0 and 0x82908A40), and their loaders (0x823A3330, 0x823A3408)
/// give the insert (`CompStore_Insert` 0x823D9E10) the link's `Name` as the
/// key. A second record of the same object and name goes over the first in
/// its place: the record (`Hardpoint`, `Name`) becomes the later one's,
/// while the linked template, kept in an index of its own (+0x60), is
/// written only for a new row and so stays the first one's.
pub(crate) fn links_of(table: &Table<'_>, vehicle: u32) -> Vec<Link> {
    let nonzero = |v: Option<u32>| v.filter(|&v| v != 0);
    let mut out: Vec<Link> = Vec::new();
    for r in table.of_template(vehicle) {
        let name = table.word(r, name_hash("Name")).unwrap_or(0);
        let hardpoint = nonzero(table.word(r, name_hash("Hardpoint")));
        match out.iter_mut().find(|l| l.name == name) {
            Some(l) => l.hardpoint = hardpoint,
            None => out.push(Link {
                name,
                template: nonzero(table.word(r, LINK)),
                hardpoint,
            }),
        }
    }
    out
}

/// Seat template `seat`'s `EntranceToSeat` rows, one an entrance. From the
/// 360 code: keyed by `EntranceLinkName` (loader 0x823A34E0, table made
/// with flags 1 by 0x82908AE0), so a second row for an entrance goes over
/// the first in its place (0x823D9E10).
fn rows_of(to_seat: &Table<'_>, seat: u32) -> Vec<EntranceToSeatRow> {
    let bit = |r: &[u8], f: &str| to_seat.word(r, name_hash(f)).is_some_and(|b| b != 0);
    let mut out: Vec<EntranceToSeatRow> = Vec::new();
    for r in to_seat.of_template(seat) {
        let Some(link_name) = to_seat
            .word(r, name_hash("EntranceLinkName"))
            .filter(|&n| n != 0)
        else {
            continue;
        };
        let row = EntranceToSeatRow {
            link_name,
            can_enter: bit(r, "CanEnter"),
            can_exit: bit(r, "CanExit"),
        };
        match out.iter_mut().find(|x| x.link_name == link_name) {
            Some(x) => *x = row,
            None => out.push(row),
        }
    }
    out
}

/// Every vehicle template's driver points, by template id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, DriverPoints> {
    let seat_links = Table::new(db, "SeatLink");
    let entrance_links = Table::new(db, "EntranceLink");
    let params = Table::new(db, "SeatParameters");
    let to_seat = Table::new(db, "EntranceToSeat");
    let driver_bit = name_hash("bIsDriverSeat");
    let is_driver = |seat: u32| {
        params
            .kept(seat)
            .and_then(|r| params.word(r, driver_bit))
            .is_some_and(|b| b != 0)
    };
    let entrances_of = |seat: u32| rows_of(&to_seat, seat);
    let mut out = HashMap::new();
    for vehicle in seat_links.templates() {
        let seats: Vec<SeatLinkRow> = links_of(&seat_links, vehicle)
            .iter()
            .filter_map(|l| {
                Some(SeatLinkRow {
                    seat_template: l.template?,
                    hardpoint: l.hardpoint,
                })
            })
            .collect();
        let entrances: Vec<(u32, Option<u32>)> = links_of(&entrance_links, vehicle)
            .iter()
            .filter(|l| l.name != 0)
            .map(|l| (l.name, l.hardpoint))
            .collect();
        if let Some(points) = choose(&seats, is_driver, entrances_of, &entrances) {
            out.insert(vehicle, points);
        }
    }
    out
}

/// How far past an entrance's `UseDistance` she may stand and still be
/// offered it, metres (0x82440F30's 1.0 at 0x820BAEE8).
pub const SEARCH_PAD: f32 = 1.0;
/// The pad of a `bLongSearchDistance` entrance of a boat afloat while she
/// swims (25.0 at 0x82B75FD0; [`search_pad`]).
pub const LONG_SEARCH_PAD: f32 = 25.0;
/// How far (flat) she must be from a `bUseDive` entrance to dive for it,
/// metres (0x8229F890 compares 9.0 at 0x820F9224 with the distance squared).
pub const DIVE_MIN: f32 = 3.0;
/// How long her dive for a boat lasts, from where she swam to the
/// entrance, seconds (1.2 at 0x820C9BB8, 0x8229FDE8).
pub const DIVE_TIME: f32 = 1.2;

/// The pad past an entrance's `UseDistance` she is offered it within
/// (0x82440F30): [`LONG_SEARCH_PAD`] for a `bLongSearchDistance` entrance
/// of a boat (vehicle type 10) afloat while she `swims` (her character
/// state 4 or 5), else [`SEARCH_PAD`]. States 4 and 5 are swimming: in
/// them the character's speed limits are its second set of four (0x82179350
/// reads +0x270 and +0x290 for them, +0x260 and +0x280 otherwise), the
/// `_HumanPhysics` `Swim` speeds that follow the `Upright` ones
/// (0x823EAE98). A ladder's long search (the other case) is not used.
pub fn search_pad(p: &EntranceParams, swims: bool, boat_afloat: bool) -> f32 {
    if p.long_search && swims && boat_afloat {
        LONG_SEARCH_PAD
    } else {
        SEARCH_PAD
    }
}

/// Whether she dives for the entrance rather than getting in where she is
/// (0x8229F890): it is `bUseDive`, she swims, the boat is afloat, and she
/// is at least [`DIVE_MIN`] from it, flat (`flat` metres).
pub fn dives(p: &EntranceParams, swims: bool, boat_afloat: bool, flat: f32) -> bool {
    p.use_dive && swims && boat_afloat && flat * flat >= DIVE_MIN * DIVE_MIN
}
/// How many entrances the search keeps (0x82440F30 stops at 16).
pub const LIST_CAP: usize = 16;
/// A vehicle whose up axis has less height than this is not got into
/// (0x82299E48) and is crawled out of (0x822A2B60): 0.5, tipped past 60°.
pub const UPRIGHT_MIN_Y: f32 = 0.5;
/// The ditch speed of a seat without `SeatParameters`, m/s (the 360
/// compares 25.0 at 0x820F02E4 with the speed squared).
pub const DEFAULT_DITCH_SPEED: f32 = 5.0;

/// An entrance template's `EntranceParameters`, as the search and exits
/// use them (defaults: the exe's reflection defaults).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntranceParams {
    pub use_distance: f32,
    pub hijack_only: bool,
    pub boarding: bool,
    pub ladder: bool,
    pub long_search: bool,
    /// `bUseDive`: swimming, she dives for it from afar ([`dives`]).
    pub use_dive: bool,
    pub speed_match: bool,
    /// `DoorName`: the vehicle's `Door` record (by its `Name`) she opens
    /// to use it ([`crate::vehicle_door`]); `None`: no door.
    pub door: Option<u32>,
}

impl Default for EntranceParams {
    fn default() -> Self {
        Self {
            use_distance: 1.0,
            hijack_only: false,
            boarding: false,
            ladder: false,
            long_search: false,
            use_dive: false,
            speed_match: false,
            door: None,
        }
    }
}

impl EntranceParams {
    /// Whether getting out through it skips the exit kinds and keeps the
    /// vehicle's speed (0x822A2B60: boarding, ladder or speed-match).
    pub fn keeps_speed(&self) -> bool {
        self.boarding || self.ladder || self.speed_match
    }
}

/// One entrance of a vehicle: its `EntranceLink` name and hardpoint and
/// its template's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entrance {
    pub name: u32,
    pub hardpoint: Option<u32>,
    pub params: EntranceParams,
}

/// One seat of a vehicle: its `SeatLink` and its template's
/// `SeatParameters` and `EntranceToSeat` rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub name: u32,
    pub hardpoint: Option<u32>,
    pub driver: bool,
    /// `bIsGunnerSeat`: its rider fires the vehicle's weapons (a tank's
    /// driver's seat is both).
    pub gunner: bool,
    /// `bIsHijackable`: its rider may be taken out of it.
    pub hijackable: bool,
    /// `bCanPlayerUse` (default 1).
    pub player_use: bool,
    /// `TossSpeedChange`, m/s; at or below 0 the seat never tosses.
    pub toss_speed: f32,
    /// `MinDitchSpeed`, m/s.
    pub min_ditch_speed: f32,
    /// `SeatDieAction`: what becomes of a rider killed in it
    /// ([`DieAction`]).
    pub die_action: DieAction,
    pub rows: Vec<EntranceToSeatRow>,
    /// Its template's `SeatToSeat` rows' `SeatLinkName`s: the seats its
    /// rider may move over to, in order.
    pub links: Vec<u32>,
    /// The vehicle's `Turret` its rider aims (its template's
    /// `ControllerTurret` `TurretName`): a tank driver's `main_turret`,
    /// the M151 gunner's pintle gun. `None`: it aims nothing.
    pub turret: Option<u32>,
    /// Its template's other `SeatParameters` bits (reflection names
    /// 0x820E85E0 to 0x820E8674, read by `Vehicle.GetSeatParams`,
    /// 0x82346AF8).
    pub flags: SeatFlags,
    /// Its turret camera, when the vehicle template has a `CameraTurret`
    /// record whose `SeatName` names it ([`SeatCamera`]).
    pub camera: Option<SeatCamera>,
}

/// What becomes of a rider killed in a seat: its `SeatParameters`
/// `SeatDieAction` (an enum field, read by 0x823F1988).
///
/// From the 360 code: the death handler (0x82289F40) hands one who dies in
/// the `InVehicle` stance to 0x82287EC0, which goes by this field. From
/// the 360's data: 0 on 378 of its seat templates (the drivers' and
/// passengers' of the VZ jeeps, the `M151`s, among them), 1 on 9 (their
/// gunners' among them), 2 on 6 (the emplaced guns'). The names here but
/// the first, the schema's default, are ours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DieAction {
    /// 0, or no record: the seat's `InVehicle` `Die` plays, then they
    /// are taken out of the seat and of the world (0x822A5820).
    #[default]
    AnimThenDisappear,
    /// 1: the seat's `InVehicle` `DieAnimatedRagdoll` plays, then they
    /// leave the seat where they are, limp.
    AnimThenRagdoll,
    /// 2: out of the seat where they sit at once, to die as on foot
    /// (0x82287F98).
    OutAtOnce,
    /// Above 2: 0x82287EC0 does nothing.
    Nothing,
}

impl DieAction {
    pub fn from_word(word: u32) -> Self {
        match word {
            0 => Self::AnimThenDisappear,
            1 => Self::AnimThenRagdoll,
            2 => Self::OutAtOnce,
            _ => Self::Nothing,
        }
    }

    /// The `InVehicle` action their death plays in the seat.
    pub fn plays(self) -> Option<&'static str> {
        match self {
            Self::AnimThenDisappear => Some("Die"),
            Self::AnimThenRagdoll => Some("DieAnimatedRagdoll"),
            Self::OutAtOnce | Self::Nothing => None,
        }
    }

    /// Whether their body is left in the world afterwards.
    pub fn leaves_body(self) -> bool {
        matches!(self, Self::AnimThenRagdoll | Self::OutAtOnce)
    }
}

/// A seat's `CameraTurret` record: the camera its rider looks through
/// while aiming its gun. From the 360 code: the camera factory 0x8243EAC0
/// builds the turret camera (class 0x820F0390, 0x824C8E80) from the
/// seat's record. From samples: the records sit on the vehicle template,
/// one a seat, named by `SeatName` (`seat_gunner` on 125 of them,
/// `seat_driver` on the M113 AA's 8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatCamera {
    /// `YawSpeed`, `PitchSpeed`: radians a second at full stick.
    pub yaw_speed: f32,
    pub pitch_speed: f32,
    /// `YawMin`/`YawMax` and `PitchMin`/`PitchMax`, radians from the
    /// gun's base (the pitch the camera's: positive down).
    pub yaw: (f32, f32),
    pub pitch: (f32, f32),
    /// `YawInputInertia`, `YawNoInputInertia`; the pitch's the same.
    pub yaw_keep: [f32; 2],
    pub pitch_keep: [f32; 2],
    /// `TurretName` (+0x58): the `Turret` record whose node the limits
    /// are about ([`crate::vehicle::VehicleSpec::camera_base`]). From the
    /// 360 code: the camera factory (0x8243EAC0, at 0x8243F058) looks the
    /// name up in the vehicle's turret store (0x83652054) and hands the
    /// camera that record's `BoneYaw`, or its `BonePitch` when it has
    /// none, which the camera keeps at +0x688.
    pub turret: Option<u32>,
}

/// A seat's `SeatParameters` bits the scripts read (`bIsRiderInvisible`
/// also hides the rider, [`VehicleSeats::hides_rider`]): `bIsCargoSeat`,
/// `bIsHijackBlocker`, `bIsRiderInvisible`, `bIsRiderVulnerable`,
/// `bIsRiderBashable`, `bIsStowable`, `bIsPlayerVulnerable`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatFlags {
    pub cargo: bool,
    pub hijack_blocker: bool,
    pub rider_invisible: bool,
    pub rider_vulnerable: bool,
    /// `bIsPlayerVulnerable` (`SeatParameters` bit 18, 0x40000): a player
    /// seated here takes damage at all (the damage event 0x822889F8 drops
    /// any hit on a seated player whose seat lacks it).
    pub player_vulnerable: bool,
    pub rider_bashable: bool,
    pub stowable: bool,
    /// Its template has a `ControllerLadder` (the store 0x83653518 that
    /// `Vehicle.IsSeatALadder`, 0x82347408, asks).
    pub ladder: bool,
}

impl Seat {
    /// What its rider does (`Vehicle.GetSeatByType`'s `d`, `g`, `p`): a
    /// driver's seat drives, even when its rider also fires (a tank's).
    pub fn role(&self) -> Role {
        if self.driver {
            Role::Driver
        } else if self.gunner {
            Role::Gunner
        } else {
            Role::Passenger
        }
    }
}

/// What a seat's rider does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Driver,
    Gunner,
    Passenger,
}

/// A `TurretCoupling` record (schema 0x823F14D8): turret `slave` follows
/// turret `primary`. A tank's gunner aims a `Turret` that only tilts the
/// gun; the ring it stands on is another, coupled to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurretCoupling {
    pub primary: u32,
    pub slave: u32,
    /// `Type` not 0: the slave takes the primary's angles (0x82275AA0, a
    /// helicopter's second pod). At 0 it is given the primary's aim point
    /// and steps toward it itself (`Turret_Step` 0x82275608).
    pub copies: bool,
}

/// A vehicle template's seats and entrances, in link order, one of each
/// name ([`links_of`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VehicleSeats {
    pub seats: Vec<Seat>,
    pub entrances: Vec<Entrance>,
    /// The vehicle template's own `Turret` records, which its seats name.
    pub turrets: Vec<TurretRecord>,
    /// The vehicle template's own `TurretCoupling` records: which of its
    /// turrets follow another.
    pub couplings: Vec<TurretCoupling>,
    /// The vehicle template's own `Door` records, which its entrances
    /// name.
    pub doors: Vec<crate::vehicle_door::Door>,
}

/// A `Turret` record's angle field `field` in radians, from its value in
/// degrees, or the field's default when the record leaves it out. From
/// the 360 code (`Comp_ReadSlow_Turret` 0x823EC738): `MinYaw`/`MinPitch`
/// -90, `MaxYaw`/`MaxPitch` 90, `MaxYawSpeed`/`MaxPitchSpeed` 20 a second.
pub fn turret_angle(value: Option<f32>, field: &str) -> f32 {
    value
        .unwrap_or(match field {
            "MinYaw" | "MinPitch" => -90.0,
            "MaxYaw" | "MaxPitch" => 90.0,
            "MaxYawSpeed" | "MaxPitchSpeed" => 20.0,
            _ => 0.0,
        })
        .to_radians()
}

/// One `Turret` record of a vehicle template: a gun mount its seat's rider
/// turns and tilts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurretRecord {
    /// Its `Name`, as seats name it (`main_turret`).
    pub name: u32,
    /// The model nodes that turn (`BoneYaw`) and that tilt (`BonePitch`)
    /// with it, by name hash; either may be missing (a mount that only
    /// tilts has no yaw bone and a 0..0 yaw).
    pub bone_yaw: Option<u32>,
    pub bone_pitch: Option<u32>,
    /// How far it turns either way of straight ahead, radians (`MinYaw`,
    /// `MaxYaw`), at most `yaw_speed` radians a second (`MaxYawSpeed`).
    pub yaw: (f32, f32),
    pub yaw_speed: f32,
    /// How far it tilts down and up, radians (`MinPitch`, `MaxPitch`), at
    /// most `pitch_speed` a second (`MaxPitchSpeed`).
    pub pitch: (f32, f32),
    pub pitch_speed: f32,
}

impl TurretRecord {
    /// Whether it turns all the way round (a tank's turret's -180..180).
    pub fn full_circle(&self) -> bool {
        self.yaw.1 - self.yaw.0 >= std::f32::consts::TAU - 1e-3
    }

    /// Whether it can be turned and tilted to `want` (yaw, pitch,
    /// radians): inside its arc and its tilt. From the 360 code: an AI
    /// rider's turret weapon may fire once its target is inside them
    /// (0x822EF8C8, from its attack 0x822C95D8), whether or not the
    /// turret has got there yet; nothing waits for it to be laid (its aim
    /// error, turret +0x1C, is only copied, 0x822EE178). The 360 code
    /// widens both by `margin` radians (its weapon's,
    /// [`ai_turret_margin`](crate::weapons::ai_turret_margin)).
    pub fn reaches(&self, want: (f32, f32), margin: f32) -> bool {
        let inside = |v: f32, (lo, hi): (f32, f32)| (lo - margin..=hi + margin).contains(&v);
        (self.full_circle() || inside(want.0, self.yaw)) && inside(want.1, self.pitch)
    }
}

impl VehicleSeats {
    /// The turret seat `seat` aims (its `ControllerTurret`'s record).
    pub fn turret_of(&self, seat: usize) -> Option<&TurretRecord> {
        let name = self.seats.get(seat)?.turret?;
        self.turrets.iter().find(|t| t.name == name)
    }

    pub fn entrance(&self, name: u32) -> Option<&Entrance> {
        self.entrances.iter().find(|e| e.name == name)
    }

    /// The seat whose `SeatLink` is named `name`.
    pub fn seat(&self, name: u32) -> Option<usize> {
        self.seats.iter().position(|s| s.name == name)
    }

    /// The driver's seat (0x8229C800: the first marked so).
    pub fn driver(&self) -> Option<usize> {
        self.seats.iter().position(|s| s.driver)
    }

    /// Whether the rider of seat `seat` (its `SeatLink` name; `None`, the
    /// driver's) is hidden while seated. From the 360 code: settling in a
    /// seat (0x822A0C30) sets the rider's render record's hide bit (+0x10
    /// bit 0) when the seat's flag word has 0x01000000, the bit
    /// `Vehicle.GetSeatParams` (0x82346AF8) reports as `IsRiderInvisible`.
    pub fn hides_rider(&self, seat: Option<u32>) -> bool {
        seat.map_or_else(|| self.driver(), |s| self.seat(s))
            .and_then(|k| self.seats.get(k))
            .is_some_and(|s| s.flags.rider_invisible)
    }

    /// The entrance seat `seat` is got out through: its first `CanExit`
    /// row naming one of the vehicle's entrances (0x8229C190).
    pub fn exit_of(&self, seat: usize) -> Option<&Entrance> {
        self.seats
            .get(seat)?
            .rows
            .iter()
            .filter(|r| r.can_exit)
            .find_map(|r| self.entrance(r.link_name))
    }

    /// The seat the `k`-th passenger seated by the scripts (`Vehicle.Enter`
    /// with `p`, or a template's passenger `Rider`) takes: the passenger
    /// seats in link order, the `k`-th, round again past the last.
    /// Inferred: the 360 seats each in the first free passenger seat, and
    /// the scripts' riders are seated one after another.
    pub fn passenger_seat(&self, k: usize) -> Option<usize> {
        let seats: Vec<usize> = (0..self.seats.len())
            .filter(|&i| self.seats[i].role() == Role::Passenger)
            .collect();
        (!seats.is_empty()).then(|| seats[k % seats.len()])
    }
}

/// Below this height over the ground a rider set out of a seat is left
/// where they are, m (0x822A23F8, 0x820BB468).
pub const SET_DOWN_LEAVE: f32 = 0.1;
/// At or above this height over the ground a rider set out of a seat
/// falls, m (0x822A23F8, 0x820C7A20).
pub const SET_DOWN_FALL: f32 = 3.0;

/// What becomes of a rider put out of a seat at height `y`, the ground
/// under them at `ground` (none found: `None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SetDown {
    /// Left standing where they were put.
    Stay,
    /// Put on the ground, at that height.
    Ground(f32),
    /// They fall (the 360 posts the fall, event 0x9E33AD21).
    Fall,
}

/// From the 360 code (`Rider_SnapToGroundOrFall`, 0x822A23F8, run as a
/// rider is set out at an exit): no ground under them, or [`SET_DOWN_FALL`]
/// or more over it, they fall; [`SET_DOWN_LEAVE`] up to that, or under the
/// ground (below 0, 0x820BAF14), they are put on it; between 0 and
/// [`SET_DOWN_LEAVE`] over it they stay.
pub fn set_down(y: f32, ground: Option<f32>) -> SetDown {
    let Some(g) = ground else {
        return SetDown::Fall;
    };
    let above = y - g;
    if above >= SET_DOWN_FALL {
        SetDown::Fall
    } else if (0.0..SET_DOWN_LEAVE).contains(&above) {
        SetDown::Stay
    } else {
        SetDown::Ground(g)
    }
}

/// Whether an entrance at `at` with `use_distance` is gathered for her at
/// `her`, the camera at `eye` looking along `aim` (0x82440F30): it must
/// have a use distance, lie ahead of the camera and within `use_distance`
/// + `pad` of her (strictly).
pub fn in_search(her: Vec3, eye: Vec3, aim: Vec3, at: Vec3, use_distance: f32, pad: f32) -> bool {
    let reach = use_distance + pad;
    use_distance > 0.0 && aim.dot(at - eye) > 0.0 && her.distance_squared(at) < reach * reach
}

/// Whether an entrance is offered for plain entry (0x8229CA90, no script
/// override): of a usable vehicle, any but a hijack-only one; of one the
/// scripts made unusable, only ladders and boarding entrances.
pub fn offered(p: &EntranceParams, vehicle_usable: bool) -> bool {
    if vehicle_usable {
        !p.hijack_only
    } else {
        p.ladder || p.boarding
    }
}

/// One gathered entrance as the pick sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    /// Which vehicle it belongs to.
    pub vehicle: usize,
    pub distance_sq: f32,
    pub use_distance: f32,
    /// The vehicle's up axis is at least [`UPRIGHT_MIN_Y`] high.
    pub upright: bool,
    /// [`offered`], and for a ladder, a path to its seat.
    pub offered: bool,
}

/// The entrance she gets in by, of those gathered, in their order
/// (0x82299E48): the nearest, a tie going to the smaller `UseDistance`;
/// but once one on the vehicle she last used is taken, only another on
/// that vehicle can replace it, and one on it replaces any other.
pub fn pick(candidates: &[Candidate], last: Option<usize>) -> Option<usize> {
    let mut best: Option<(usize, usize, f32, f32)> = None;
    for (i, c) in candidates.iter().enumerate() {
        if !c.upright || !c.offered {
            continue;
        }
        let (bv, bd, bu) = best.map_or((None, 1.0e30, 1.0e30), |(_, v, d, u)| (Some(v), d, u));
        let on_last = |v: Option<usize>| v.is_some() && v == last;
        let nearer = c.distance_sq < bd || (c.distance_sq == bd && c.use_distance < bu);
        let same_standing = bv == Some(c.vehicle)
            || (!on_last(bv) && !on_last(Some(c.vehicle)))
            || (bv.is_none() && last.is_none());
        if (!on_last(bv) && on_last(Some(c.vehicle))) || (nearer && same_standing) {
            best = Some((i, c.vehicle, c.distance_sq, c.use_distance));
        }
    }
    best.map(|(i, ..)| i)
}

/// The seat she takes through entrance `entrance` (0x8229A1C8): the first
/// in `SeatLink` order that she may use, is not `taken`, and has a
/// `CanEnter` row naming the entrance.
pub fn seat_for_entrance(
    seats: &[Seat],
    entrance: u32,
    taken: impl Fn(usize) -> bool,
) -> Option<usize> {
    seats.iter().enumerate().position(|(i, s)| {
        s.player_use
            && !taken(i)
            && s.rows
                .iter()
                .any(|r| r.can_enter && r.link_name == entrance)
    })
}

/// The seat she takes from its rider through entrance `entrance` when it
/// leads to no free one and is not hijack-only (0x8229A3C0): the first in
/// `SeatLink` order that is `bIsHijackable`, has a `CanEnter` row naming
/// the entrance, and whose rider is of another faction than hers
/// (`other_side`: occupied, and so; 0x82251E68). `None`: no way in.
pub fn hijack_seat(
    seats: &[Seat],
    entrance: u32,
    other_side: impl Fn(usize) -> bool,
) -> Option<usize> {
    seats.iter().enumerate().position(|(i, s)| {
        s.hijackable
            && other_side(i)
            && s.rows
                .iter()
                .any(|r| r.can_enter && r.link_name == entrance)
    })
}

/// Whoever drives a vehicle, as hero.lua's `EnterPassengerCallback` asks
/// of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverRider {
    /// A player drives (`Object.IsPlayerControlled`).
    pub player: bool,
    /// Their relation to her is at least neutral (`Ai.GetRelation` >= 0).
    pub friendly: bool,
}

/// What follows her sitting down in a passenger's or gunner's seat
/// ([`slide_over`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideOver {
    /// She stays in her seat; why, as the script prints it.
    Stay(&'static str),
    /// She moves over to the driver's seat (index `to`), once its rider,
    /// if any, has got out (`driver_out`).
    Slide { to: usize, driver_out: bool },
}

/// hero.lua's `EnterPassengerCallback`, run when she sits down in seat
/// `her` of a vehicle (labelled `Car` or `Truck`: `car_or_truck`) whose
/// driver's seat holds `driver`: she moves over to drive when her seat
/// has a `SeatToSeat` link to the driver's seat, in a car or truck whose
/// driver is put out first, or in any vehicle with nobody driving. Not
/// from a gunner's seat with nobody, or a friend, driving; not from a
/// ladder (`ladder`, `Vehicle.IsSeatALadder`).
pub fn slide_over(
    seats: &[Seat],
    her: usize,
    car_or_truck: bool,
    driver: Option<DriverRider>,
    ladder: bool,
) -> SlideOver {
    let d = seats.iter().position(|s| s.driver);
    if d == Some(her) {
        return SlideOver::Stay("she drives");
    }
    if ladder {
        return SlideOver::Stay("a ladder");
    }
    let gunner = seats.get(her).is_some_and(|s| s.role() == Role::Gunner);
    match driver {
        Some(r) if r.player => return SlideOver::Stay("Transfer aborted - Driver is a player"),
        Some(_) if !car_or_truck => {
            return SlideOver::Stay("Transfer failed - Unsupported vehicle type");
        }
        Some(r) if gunner && r.friendly => {
            return SlideOver::Stay("Transfer aborted - In Gunner seat and driver is friendly");
        }
        None if gunner => return SlideOver::Stay("Transfer aborted - In gunner seat w/o driver"),
        _ => {}
    }
    let Some(to) = d else {
        return SlideOver::Stay("Transfer failed - No driver seat or drive seat is blocked");
    };
    if !seats[her].links.contains(&seats[to].name) {
        return SlideOver::Stay("Transfer failed - No Link between driver seat and current seat");
    }
    SlideOver::Slide {
        to,
        driver_out: driver.is_some(),
    }
}

/// A gunner's seat she may get into through an entrance of its own
/// (0x8229A1C8 seats her by the entrance she uses): the first, in
/// `SeatLink` order, that is a gunner's (not the driver's), usable by
/// her, with a `CanEnter` row naming one of the vehicle's entrances; the
/// seat's index and that entrance's name. How she reaches a gunner's seat
/// on the 360, which has no key for moving seats.
pub fn gunner_entrance(v: &VehicleSeats) -> Option<(usize, u32)> {
    v.seats.iter().enumerate().find_map(|(i, s)| {
        if s.role() != Role::Gunner || !s.player_use {
            return None;
        }
        let e = s
            .rows
            .iter()
            .filter(|r| r.can_enter)
            .find(|r| v.entrance(r.link_name).is_some())?;
        Some((i, e.link_name))
    })
}

/// The seat a rider of seat `from` moves to (0x822A6FF0, `TransferToSeat`,
/// which fails for an occupied seat): the first of its `SeatToSeat` links
/// naming another seat of the vehicle that is not `taken`.
pub fn transfer_to(seats: &[Seat], from: usize, taken: impl Fn(usize) -> bool) -> Option<usize> {
    seats
        .get(from)?
        .links
        .iter()
        .filter_map(|&n| seats.iter().position(|s| s.name == n))
        .find(|&i| i != from && !taken(i))
}

impl Seat {
    /// Whether a change of `jolt` m/s in the vehicle's velocity over one
    /// 360 update throws its rider (0x822A2B60's toss; 0x8218A138's crash
    /// ejection): over its `TossSpeedChange`, where it has one above 0.
    pub fn tosses_at(&self, jolt: f32) -> bool {
        self.toss_speed > 0.0 && jolt > 0.0 && self.toss_speed * self.toss_speed < jolt * jolt
    }
}

/// How she leaves a seat (0x822A2B60's result).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitKind {
    /// 0: the exit clip at the entrance.
    Animated,
    /// 1: out of a vehicle on its side or roof.
    Crawl,
    /// 2: a bail-out at speed, or from a helicopter in the air.
    Ditch,
    /// 3: thrown off (bikes, boats).
    Toss,
    /// 5: the way out is blocked; she is put at a clear point.
    Snap,
}

/// How she gets out of `seat` through `exit`, the vehicle moving at
/// `speed` m/s, its velocity having changed by `jolt` m/s over the last
/// 360 update ([`crate::Physics::vehicle_jolt`]), with its up axis `up_y`
/// high; `airborne` for a helicopter whose landed share is 0.5 or less;
/// `blocked` when the sweep from her to the exit hits something
/// (0x822A2B60).
///
/// From the 360 code: a toss is not a fast exit. 0x822A2B60 compares the
/// seat's `TossSpeedChange` squared with the vehicle's vfunc +0x68, which
/// for a car or bike (0x82188A78) is the squared change of its velocity
/// over one update (+0x14C, kept by 0x8218A138): a crash. Only the ditch
/// compares the speed itself (vfunc +0x4C) with `MinDitchSpeed`. Xenia
/// (knockdown-time.md): a Chopper (`TossSpeedChange` 15) left at 17.5 m/s
/// ditches; the same bike stopping from 19.4 m/s in two frames throws her.
pub fn exit_kind(
    seat: Option<&Seat>,
    exit: Option<&EntranceParams>,
    speed: f32,
    jolt: f32,
    airborne: bool,
    up_y: f32,
    blocked: bool,
) -> ExitKind {
    if !exit.is_some_and(EntranceParams::keeps_speed) {
        if let Some(s) = seat
            && s.tosses_at(jolt)
        {
            return ExitKind::Toss;
        }
        let ditch = seat.map_or(DEFAULT_DITCH_SPEED, |s| s.min_ditch_speed);
        if ditch * ditch < speed * speed || airborne {
            return ExitKind::Ditch;
        }
    }
    if up_y < UPRIGHT_MIN_Y {
        ExitKind::Crawl
    } else if blocked {
        ExitKind::Snap
    } else {
        ExitKind::Animated
    }
}

/// The turns, from the vehicle's heading, of the eight places the clear
/// point search tries in order (0x8239F440's table at 0x82DE88B8): front
/// corners, back corners, the sides, behind, ahead.
pub const CLEAR_TURNS: [f32; 8] = [
    std::f32::consts::FRAC_PI_4,
    -std::f32::consts::FRAC_PI_4,
    3.0 * std::f32::consts::FRAC_PI_4,
    -3.0 * std::f32::consts::FRAC_PI_4,
    std::f32::consts::FRAC_PI_2,
    -std::f32::consts::FRAC_PI_2,
    std::f32::consts::PI,
    0.0,
];
/// How far past the vehicle's bounding radius the clear point search
/// looks, metres (0x82B7C10C).
pub const CLEAR_PAD: f32 = 1.5;

/// How far down the clear point search looks for the ground, from the
/// vehicle's middle and from each place, metres (0x820B7FB8).
pub const CLEAR_DROP: f32 = 50.0;
/// How far from the vehicle's hull the search leaves her, metres
/// (0x82B7C110): its sweep back from a place to the vehicle ends there.
pub const CLEAR_GAP: f32 = 0.75;
/// A place whose rise or drop from the vehicle is more than this share of
/// the way there is refused (0x82B7C108).
pub const CLEAR_STEEP: f32 = 0.5;

/// Whether the way between two places is too steep for the clear point
/// search ([`CLEAR_STEEP`]).
pub fn too_steep(from: Vec3, to: Vec3) -> bool {
    (to - from).normalize_or_zero().y.abs() > CLEAR_STEEP
}

/// How fast she crawls out of an overturned vehicle, m/s (0x82B7C0FC).
pub const CRAWL_SPEED: f32 = 2.25;

/// Her way out of an overturned vehicle (the exit slide: made by
/// 0x822A1A28 -> 0x8239ECB0, stepped by 0x8239F010): from the ground under
/// its middle straight to the clear point search's place, at
/// [`CRAWL_SPEED`], facing along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crawl {
    pub from: Vec3,
    pub to: Vec3,
    /// How far along she is, metres.
    pub gone: f32,
}

impl Crawl {
    pub fn new(from: Vec3, to: Vec3) -> Self {
        Self {
            from,
            to,
            gone: 0.0,
        }
    }

    /// A step of `dt` seconds on; whether she is there.
    pub fn step(&mut self, dt: f32) -> bool {
        self.gone += CRAWL_SPEED * dt;
        self.gone >= self.from.distance(self.to)
    }

    /// Where she is, and her heading (radians, 0 along +z).
    pub fn at(&self) -> (Vec3, f32) {
        let way = (self.to - self.from).normalize_or(Vec3::Z);
        (self.from + way * self.gone, way.x.atan2(way.z))
    }
}

/// The places the clear point search (0x8239F440, from 0x822A13D0) tries
/// for her, in order, flat: out from the middle of the vehicle's box
/// `centre` by its bounding `radius` plus [`CLEAR_PAD`], turned
/// [`CLEAR_TURNS`] from its heading `yaw` (radians about up, 0 along +z).
/// The first where she fits is taken. That a turn is measured the way
/// `yaw` is (towards +x) is inferred.
pub fn clear_points(centre: Vec3, yaw: f32, radius: f32) -> [Vec3; 8] {
    CLEAR_TURNS.map(|turn| {
        let a = yaw + turn;
        centre + Vec3::new(a.sin(), 0.0, a.cos()) * (radius + CLEAR_PAD)
    })
}

/// How far over her exit's place she is put as she ditches out, m: up
/// 0.5 (0x822A1B70: the world's up, 0x82B5E578, times 0x82B7C118).
pub const DITCH_RISE: f32 = 0.5;

/// Her speed as she ditches out (0x822A1B70): 2 m/s along the vehicle's
/// way of travel, 1.5 up and 1.5 out through the exit (`out`, from the
/// vehicle towards her).
pub fn ditch_velocity(vehicle_velocity: Vec3, out: Vec3) -> Vec3 {
    vehicle_velocity.normalize_or_zero() * 2.0 + Vec3::Y * 1.5 + out.normalize_or_zero() * 1.5
}

/// How far up or down an object may go before it is taken away, m
/// (`Removal_CheckHeight` 0x822569C0: past ±2,048 it goes to the
/// removal queue 0x8357F9B8, unless the player drives it).
pub const WORLD_HEIGHT: f32 = 2048.0;

/// Whether height `y` is out of the world ([`WORLD_HEIGHT`]).
pub fn out_of_world(y: f32) -> bool {
    !(-WORLD_HEIGHT..=WORLD_HEIGHT).contains(&y)
}

/// What happens to a rider just out of an entrance, by their height over
/// the ground under them (`Rider_LeaveEntrance` 0x822A25A0,
/// `Rider_SnapToGroundOrFall` 0x822A23F8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leave {
    /// [`FALL_FROM`] or more over it, or no ground found within
    /// [`GROUND_REACH`]: a fall begins (event 0x9E33AD21 on the animation
    /// bus; inferred a fall).
    Fall,
    /// Put on the ground, this far down (negative: up out of it).
    Ground(f32),
    /// Under [`SNAP_FROM`] over it: left where they are.
    Stay,
}

/// A rider this far or more over the ground falls, metres.
pub const FALL_FROM: f32 = 3.0;
/// A rider under this over the ground is left there, metres.
pub const SNAP_FROM: f32 = 0.1;
/// How far down the ground is looked for, metres (0x822ED5D8).
pub const GROUND_REACH: f32 = 1000.0;

/// [`Leave`] for a rider `over` metres above the ground under them
/// (`None`: none found).
pub fn leave_entrance(over: Option<f32>) -> Leave {
    match over {
        None => Leave::Fall,
        Some(d) if d >= FALL_FROM => Leave::Fall,
        Some(d) if (0.0..SNAP_FROM).contains(&d) => Leave::Stay,
        Some(d) => Leave::Ground(d),
    }
}

/// How far over the feet a spot is tested from, metres (0x82B7C0E8): a
/// spot deeper than this under the terrain is not clear (0x8229A8D8).
pub const SPOT_RISE: f32 = 0.6;
/// The clear point search lifts a spot onto the terrain over it only when
/// that is nearer than this over the point it tests, metres (0x820BB1F8).
pub const SPOT_LIFT: f32 = 30.0;

/// Whether a spot with the feet at `y` is under the `terrain` there
/// ([`crate::Physics::terrain_height`]): `Rider_IsSpotClear` 0x8229A8D8,
/// asked as a rider leaves a seat (0x822A2648), is false there, whatever
/// else is about, and the rider goes to the clear point search's place.
pub fn under_terrain(y: f32, terrain: Option<f32>) -> bool {
    terrain.is_some_and(|t| y + SPOT_RISE < t)
}

/// The height a spot at `y` is put at by the clear point search
/// (0x8239F440): onto the `terrain` when that is over the point it tests,
/// [`SPOT_RISE`] over `y`, by less than [`SPOT_LIFT`].
pub fn lifted(y: f32, terrain: Option<f32>) -> f32 {
    match terrain {
        Some(t) if under_terrain(y, terrain) && t - (y + SPOT_RISE) < SPOT_LIFT => t,
        _ => y,
    }
}

/// Every vehicle template's seats and entrances, by template id.
pub fn read_vehicles(db: &Layer<'_>) -> HashMap<u32, VehicleSeats> {
    let mut doors = crate::vehicle_door::read(db);
    let seat_links = Table::new(db, "SeatLink");
    let entrance_links = Table::new(db, "EntranceLink");
    let seat_params = Table::new(db, "SeatParameters");
    let entrance_params = Table::new(db, "EntranceParameters");
    let to_seat = Table::new(db, "EntranceToSeat");
    let seat_to_seat = Table::new(db, "SeatToSeat");
    let controller = Table::new(db, "ControllerTurret");
    let ladder = Table::new(db, "ControllerLadder");
    let turret = Table::new(db, "Turret");
    let camera_turret = Table::new(db, "CameraTurret");
    let coupling = Table::new(db, "TurretCoupling");
    let h = name_hash;
    let name = h("Name");
    let nonzero = |v: Option<u32>| v.filter(|&v| v != 0);
    let bit = |t: &Table<'_>, r: &[u8], f: &str| t.word(r, h(f)).is_some_and(|b| b != 0);
    let params_of = |entrance: u32| {
        let d = EntranceParams::default();
        let Some(r) = entrance_params.kept(entrance) else {
            return d;
        };
        EntranceParams {
            use_distance: entrance_params
                .float(r, h("UseDistance"))
                .unwrap_or(d.use_distance),
            hijack_only: bit(&entrance_params, r, "bHijackOnly"),
            boarding: bit(&entrance_params, r, "bBoarding"),
            ladder: bit(&entrance_params, r, "bLadder"),
            long_search: bit(&entrance_params, r, "bLongSearchDistance"),
            use_dive: bit(&entrance_params, r, "bUseDive"),
            speed_match: bit(&entrance_params, r, "bSpeedMatchOnExit"),
            door: entrance_params.word(r, h("DoorName")).filter(|&n| n != 0),
        }
    };
    let mut out = HashMap::new();
    for vehicle in seat_links.templates() {
        let seats = links_of(&seat_links, vehicle)
            .into_iter()
            .filter_map(|link| {
                let template = link.template?;
                let p = seat_params.kept(template);
                let float =
                    |f: &str, d: f32| p.and_then(|p| seat_params.float(p, h(f))).unwrap_or(d);
                let seat_name = link.name;
                let camera = camera_turret
                    .of_template(vehicle)
                    .iter()
                    .find(|c| camera_turret.word(c, h("SeatName")) == Some(seat_name))
                    .and_then(|c| {
                        let f = |n: &str| camera_turret.float(c, h(n));
                        Some(SeatCamera {
                            yaw_speed: f("YawSpeed")?,
                            pitch_speed: f("PitchSpeed")?,
                            yaw: (f("YawMin")?, f("YawMax")?),
                            pitch: (f("PitchMin")?, f("PitchMax")?),
                            yaw_keep: [f("YawInputInertia")?, f("YawNoInputInertia")?],
                            pitch_keep: [f("PitchInputInertia")?, f("PitchNoInputInertia")?],
                            turret: nonzero(camera_turret.word(c, h("TurretName"))),
                        })
                    });
                Some(Seat {
                    name: seat_name,
                    camera,
                    hardpoint: link.hardpoint,
                    driver: p.is_some_and(|p| bit(&seat_params, p, "bIsDriverSeat")),
                    gunner: p.is_some_and(|p| bit(&seat_params, p, "bIsGunnerSeat")),
                    hijackable: p.is_some_and(|p| bit(&seat_params, p, "bIsHijackable")),
                    player_use: p.is_none_or(|p| {
                        seat_params
                            .word(p, h("bCanPlayerUse"))
                            .is_none_or(|b| b != 0)
                    }),
                    toss_speed: float("TossSpeedChange", -1.0),
                    min_ditch_speed: float("MinDitchSpeed", DEFAULT_DITCH_SPEED),
                    die_action: DieAction::from_word(
                        p.and_then(|p| seat_params.word(p, h("SeatDieAction")))
                            .unwrap_or(0),
                    ),
                    rows: rows_of(&to_seat, template),
                    links: seat_to_seat
                        .of_template(template)
                        .iter()
                        .filter_map(|r| nonzero(seat_to_seat.word(r, h("SeatLinkName"))))
                        .collect(),
                    turret: controller
                        .of_template(template)
                        .first()
                        .and_then(|r| nonzero(controller.word(r, h("TurretName")))),
                    flags: {
                        let b = |f: &str| p.is_some_and(|p| bit(&seat_params, p, f));
                        SeatFlags {
                            cargo: b("bIsCargoSeat"),
                            hijack_blocker: b("bIsHijackBlocker"),
                            rider_invisible: b("bIsRiderInvisible"),
                            rider_vulnerable: b("bIsRiderVulnerable"),
                            player_vulnerable: b("bIsPlayerVulnerable"),
                            rider_bashable: b("bIsRiderBashable"),
                            stowable: b("bIsStowable"),
                            ladder: !ladder.of_template(template).is_empty(),
                        }
                    },
                })
            })
            .collect();
        let entrances = links_of(&entrance_links, vehicle)
            .into_iter()
            .filter(|l| l.name != 0)
            .map(|l| Entrance {
                name: l.name,
                hardpoint: l.hardpoint,
                params: l.template.map(params_of).unwrap_or_default(),
            })
            .collect();
        let deg = |r: &[u8], f: &str| turret_angle(turret.float(r, h(f)), f);
        let turrets = turret
            .of_template(vehicle)
            .iter()
            .filter_map(|r| {
                Some(TurretRecord {
                    name: nonzero(turret.word(r, name))?,
                    bone_yaw: nonzero(turret.word(r, h("BoneYaw"))),
                    bone_pitch: nonzero(turret.word(r, h("BonePitch"))),
                    yaw: (deg(r, "MinYaw"), deg(r, "MaxYaw")),
                    yaw_speed: deg(r, "MaxYawSpeed"),
                    pitch: (deg(r, "MinPitch"), deg(r, "MaxPitch")),
                    pitch_speed: deg(r, "MaxPitchSpeed"),
                })
            })
            .collect();
        out.insert(
            vehicle,
            VehicleSeats {
                seats,
                entrances,
                turrets,
                couplings: coupling
                    .of_template(vehicle)
                    .iter()
                    .filter_map(|r| {
                        Some(TurretCoupling {
                            primary: nonzero(coupling.word(r, h("PrimaryTurretName")))?,
                            slave: nonzero(coupling.word(r, h("SlaveTurretName")))?,
                            copies: coupling.word(r, h("Type")).is_some_and(|t| t != 0),
                        })
                    })
                    .collect(),
                doors: doors.remove(&vehicle).unwrap_or_default(),
            },
        );
    }
    out
}

// ---- AI boarding, seat claims, blocked entrances (round riders) ----
//
// From the 360 code (the field registrations name the bits: the seat's
// `SeatParameters` word, 0x823F1988, bit 31 `bIsDriverSeat` down to bit
// 18 `bIsPlayerVulnerable`; the entrance's `EntranceParameters` word at
// record +0x18, 0x823F1CA0, bit 31 `bHijackOnly`, 30 `bBoarding`, 29
// `bLadder`, 28 `bLongSearchDistance`, 27 `bUseDive`, 26
// `bSpeedMatchOnExit`).

/// The share of the vehicle's box width, across, that counts as near it
/// when an AI picks an entrance (0x8229D388: 0.6 at 0x82B7D82C).
pub const AI_NEAR_SHARE: f32 = 0.6;
/// What an entrance's score is cut to when it lies near the vehicle's
/// middle and the person is not near it (0x8229D388: 0.1 at 0x820BB468).
pub const AI_FAR_SIDE: f32 = 0.1;
/// The box an AI's entrance pick sizes a vehicle by when it has none
/// (0x8229D388's defaults): 4 m wide.
pub const AI_DEFAULT_BOX_WIDTH: f32 = 4.0;

/// Whether an AI may pick entrance `p` (0x8229D388): not a hijack-only
/// one (`bHijackOnly`, bit 31) nor a ladder (`bLadder`, bit 29).
pub fn ai_may_use(p: &EntranceParams) -> bool {
    !p.hijack_only && !p.ladder
}

/// An entrance's score for an AI at `person` (0x8229D388): 1 / (d² + 1)
/// of its distance, cut to [`AI_FAR_SIDE`] of that when the person is
/// farther from it than r and it lies within r (flat) of the vehicle's
/// origin `vehicle`, r being [`AI_NEAR_SHARE`] of the box's width.
pub fn ai_entrance_score(person: Vec3, entrance: Vec3, vehicle: Vec3, box_width: f32) -> f32 {
    let r = box_width * AI_NEAR_SHARE;
    let d2 = person.distance_squared(entrance);
    let score = 1.0 / (d2 + 1.0);
    let flat = (entrance.x - vehicle.x).powi(2) + (entrance.z - vehicle.z).powi(2);
    if d2 > r * r && flat < r * r {
        score * AI_FAR_SIDE
    } else {
        score
    }
}

/// The entrance an AI at `person` heads for (0x8229D388): of `entrances`
/// (index, world place, parameters) it may use ([`ai_may_use`]), the best
/// scored ([`ai_entrance_score`]), the first of equals; with its
/// distance squared, which the claim scores.
pub fn ai_pick_entrance(
    person: Vec3,
    vehicle: Vec3,
    box_width: f32,
    entrances: &[(usize, Vec3, EntranceParams)],
) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32, f32)> = None;
    for &(i, at, p) in entrances {
        if !ai_may_use(&p) {
            continue;
        }
        let score = ai_entrance_score(person, at, vehicle, box_width);
        if best.is_none_or(|b| score > b.2) {
            best = Some((i, person.distance_squared(at), score));
        }
    }
    best.map(|(i, d2, _)| (i, d2))
}

/// How long a claim on a seat is kept, seconds (0x8229C058 stores 20.0,
/// 0x820BB204, with it; what counts it down was not traced).
pub const CLAIM_HOLD: f32 = 20.0;

/// A claim's score for an AI whose picked entrance is `d2` away, squared
/// (0x8229C058: 100 / (d² + 100), 0x820D9F18).
pub fn claim_score(d2: f32) -> f32 {
    100.0 / (d2 + 100.0)
}

/// An AI's claim on a seat (`RuntimeClaim`, store 0x83656DB4): who, how
/// well placed, and how long it is kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatClaim {
    pub claimant: u32,
    pub score: f32,
    pub hold: f32,
}

/// Whether `claimant` may claim a seat held by `old` with `score`
/// (0x8229C058): it is free, already theirs, or their score is at least
/// the holder's. A rider already seated claims nothing (the caller's).
pub fn claim_stands(old: Option<&SeatClaim>, claimant: u32, score: f32) -> bool {
    old.is_none_or(|o| o.claimant == claimant || o.score <= score)
}

/// Whether a player riding a vehicle is kept from all damage, `seat` the
/// seat she rides in (`None` where the vehicle has no seat data).
///
/// From the 360 code (`Damage_ApplyToHealth` 0x822889F8): for a player's
/// health, unless the hit is a crusher's (its last argument), a player
/// linked to a seat (`RiderLink` 0x836540FC) takes nothing when that
/// seat's `SeatParameters` (0x83653E8C) is missing or lacks
/// `bIsPlayerVulnerable` (bit 18, 0x40000, which the field reader
/// 0x823F1988 defaults to off). On foot she is never kept from it.
pub fn shields_player(riding: bool, seat: Option<&Seat>) -> bool {
    riding && !seat.is_some_and(|s| s.flags.player_vulnerable)
}

/// Whether a rider of `seat` keeps their character controller on while
/// seated (0x822A0958 on getting in, 0x8229B6C8 on switching): a seat
/// with `bIsRiderVulnerable` (bit 23, 0x800000). Every other seat turns
/// it off for the ride and back on at the exit.
pub fn keeps_controller(seat: &Seat) -> bool {
    seat.flags.rider_vulnerable
}

/// Whether getting out through `p` gives the rider the vehicle's
/// velocity (0x822A2648: `bBoarding`, `bLadder` or `bSpeedMatchOnExit`,
/// bits 30, 29 and 26); a ladder's also takes no attachment row. The
/// same as [`EntranceParams::keeps_speed`].
pub fn exit_takes_velocity(p: &EntranceParams) -> bool {
    p.keeps_speed()
}

/// How far up the blocked-entrance lines are raised, metres (0x8229ADE8:
/// 1.0 at 0x820BAEE8).
pub const BLOCK_LINE_RAISE: f32 = 1.0;

/// The two lines 0x8229ADE8 tests for an entrance at `entrance` leading
/// to a seat at `seat`, for a person at `person`: person to entrance,
/// then entrance to seat. The seat's point is always raised by
/// [`BLOCK_LINE_RAISE`]; the person's and the entrance's unless the
/// person's kind is 0x614DB965 (`raise` false; which kind that is was
/// not identified).
pub fn block_lines(person: Vec3, entrance: Vec3, seat: Vec3, raise: bool) -> [(Vec3, Vec3); 2] {
    let up = Vec3::Y * BLOCK_LINE_RAISE;
    let lift = if raise { up } else { Vec3::ZERO };
    [
        (person + lift, entrance + lift),
        (entrance + lift, seat + up),
    ]
}

/// What a blocked-entrance line met first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineHit {
    Nothing,
    /// The vehicle the entrance is on.
    OwnVehicle,
    /// Anything else.
    Other,
}

/// Whether an entrance is blocked (0x8229ADE8): not for a `bUseDive`
/// one (bit 27); else when either line ([`block_lines`]) meets anything
/// but the vehicle itself. The player's use key does nothing at a blocked
/// entrance (0x824333E0).
pub fn entrance_blocked(p: &EntranceParams, lines: [LineHit; 2]) -> bool {
    !p.use_dive && lines.contains(&LineHit::Other)
}

/// Why a seat switch (0x822A6FF0, `Vehicle.TransferToSeat`) is refused:
/// the rider event 9 it posts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchRefused {
    /// The rider sits in no seat.
    NotSeated,
    /// Someone sits in the seat, or is headed for it (0x8229CD10).
    Taken,
    /// The rider is getting in, out or over already (its `Rider` state
    /// is not idle).
    Busy,
}

/// A seat switch's checks, in the 360's order (0x822A6FF0). Allowed, the
/// rider's state becomes 3 (moving over), event 10 is posted, and the
/// switch plays a clip or happens at once (0x822A7198, event 11).
pub fn may_switch(seated: bool, taken: bool, busy: bool) -> Result<(), SwitchRefused> {
    if !seated {
        Err(SwitchRefused::NotSeated)
    } else if taken {
        Err(SwitchRefused::Taken)
    } else if busy {
        Err(SwitchRefused::Busy)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // A `Turret` record without its speeds turns at 20 degrees a second
    // (90 in 4.5 s), within +-90 degrees, as on the 360 (0x823EC738).
    /// A spot under the terrain is not clear and goes up onto it; one
    /// within the test's rise of it, over it, or far down under it (a cave)
    /// stays (0x8229A8D8, 0x8239F440).
    #[test]
    fn a_spot_under_the_terrain_is_lifted_onto_it() {
        assert!(under_terrain(-47.0, Some(-46.2)));
        assert_eq!(lifted(-47.0, Some(-46.2)), -46.2);
        for (y, t) in [(-46.7, Some(-46.2)), (3.0, Some(1.0)), (3.0, None)] {
            assert!(!under_terrain(y, t));
            assert_eq!(lifted(y, t), y);
        }
        assert!(under_terrain(-40.0, Some(0.0)));
        assert_eq!(lifted(-40.0, Some(0.0)), -40.0);
    }

    #[test]
    fn a_turret_record_without_speeds_or_limits_takes_the_360s_defaults() {
        let r = |d: f32| d.to_radians();
        let speed = super::turret_angle(None, "MaxYawSpeed");
        assert!((speed * 4.5 - r(90.0)).abs() < 1e-5);
        assert_eq!(super::turret_angle(None, "MaxPitchSpeed"), speed);
        assert_eq!(super::turret_angle(None, "MinYaw"), r(-90.0));
        assert_eq!(super::turret_angle(None, "MaxPitch"), r(90.0));
        assert_eq!(super::turret_angle(Some(45.0), "MaxYawSpeed"), r(45.0));
        assert_eq!(super::turret_angle(Some(0.0), "MaxYaw"), 0.0);
    }

    use super::*;

    /// The exit slide: 4.5 m at 2.25 m/s takes 2 s, heading along it, and
    /// a place up or down by over half the way is refused.
    #[test]
    fn she_crawls_out_straight_at_the_slides_speed() {
        let from = Vec3::new(1.0, 2.0, 3.0);
        let mut c = Crawl::new(from, from + Vec3::X * 4.5);
        let mut t = 0.0f32;
        while !c.step(1.0 / 60.0) {
            t += 1.0 / 60.0;
        }
        assert!((t - 2.0).abs() < 0.04, "{t}");
        let (at, yaw) = c.at();
        assert!(at.distance(c.to) < 0.05, "{at}");
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(!too_steep(from, from + Vec3::new(2.0, 1.0, 0.0)));
        assert!(too_steep(from, from + Vec3::new(1.0, -1.0, 0.0)));
    }

    // 0x822569C0: past ±2,048 m it is taken away.
    #[test]
    fn an_object_past_2048_m_up_or_down_is_out_of_the_world() {
        assert!(!out_of_world(0.0));
        assert!(!out_of_world(2048.0));
        assert!(!out_of_world(-2048.0));
        assert!(out_of_world(2048.5));
        assert!(out_of_world(-3000.0));
    }

    // 0x822A23F8: 3 m or more over the ground (or none under): a fall;
    // 0.1 to 3 m, or below it: onto it; under 0.1 m: left.
    #[test]
    fn a_rider_out_of_an_entrance_falls_lands_or_stays_by_height() {
        assert_eq!(leave_entrance(None), Leave::Fall);
        assert_eq!(leave_entrance(Some(20.0)), Leave::Fall);
        assert_eq!(leave_entrance(Some(3.0)), Leave::Fall);
        assert_eq!(leave_entrance(Some(2.9)), Leave::Ground(2.9));
        assert_eq!(leave_entrance(Some(0.1)), Leave::Ground(0.1));
        assert_eq!(leave_entrance(Some(0.05)), Leave::Stay);
        assert_eq!(leave_entrance(Some(-0.3)), Leave::Ground(-0.3));
    }

    const DRIVER_TPL: u32 = 0x8000_63dc;
    const RIGHT_TPL: u32 = 0x8000_63dd;

    /// The 68 Valiant (4 door)'s data as read (round PR3), less its rear
    /// seats: `seat_front_right` linked first, `seat_driver` after.
    fn valiant() -> (Vec<SeatLinkRow>, Vec<(u32, Option<u32>)>) {
        let seats = vec![
            SeatLinkRow {
                seat_template: RIGHT_TPL,
                hardpoint: Some(0xd6eb_e292),
            },
            SeatLinkRow {
                seat_template: DRIVER_TPL,
                hardpoint: Some(0xd721_fc8c),
            },
        ];
        let entrances = vec![
            (name_hash("entrance_front_right"), Some(0x688c_4858)),
            (name_hash("entrance_driver"), Some(0x8869_e876)),
        ];
        (seats, entrances)
    }

    fn rows(seat: u32) -> Vec<EntranceToSeatRow> {
        let (name, enter, exit) = match seat {
            DRIVER_TPL => ("entrance_driver", true, true),
            _ => ("entrance_front_right", true, true),
        };
        vec![EntranceToSeatRow {
            link_name: name_hash(name),
            can_enter: enter,
            can_exit: exit,
        }]
    }

    /// An AI scores entrances 1 / (d² + 1), a tenth of that for one near
    /// the vehicle's middle when it stands off it, and never picks a
    /// hijack-only one or a ladder (0x8229D388).
    #[test]
    fn an_ai_picks_the_best_scored_entrance() {
        let car = Vec3::ZERO;
        // r = 2.4 m for the default 4 m box.
        let side = Vec3::new(-1.0, 0.0, 0.0);
        let near = Vec3::new(-2.0, 0.0, 0.0);
        assert!((ai_entrance_score(near, side, car, 4.0) - 0.5).abs() < 1e-6);
        let far = Vec3::new(3.0, 0.0, 0.0);
        let d2 = 16.0f32;
        assert!((ai_entrance_score(far, side, car, 4.0) - 0.1 / (d2 + 1.0)).abs() < 1e-6);
        let out_back = Vec3::new(3.0, 0.0, 3.0);
        assert!((ai_entrance_score(far, out_back, car, 4.0) - 1.0 / 10.0).abs() < 1e-6);
        let plain = EntranceParams::default();
        let hijack = EntranceParams {
            hijack_only: true,
            ..plain
        };
        let ladder = EntranceParams {
            ladder: true,
            ..plain
        };
        let list = [
            (0, side, plain),
            (1, out_back, plain),
            (2, Vec3::new(2.9, 0.0, 0.0), hijack),
            (3, Vec3::new(2.9, 0.0, 0.1), ladder),
        ];
        assert_eq!(ai_pick_entrance(far, car, 4.0, &list).map(|p| p.0), Some(1));
        assert_eq!(ai_pick_entrance(far, car, 4.0, &list[2..]), None);
    }

    /// A claim scores 100 / (d² + 100) and stands unless a claimant at
    /// least as well placed takes it (0x8229C058).
    #[test]
    fn a_seat_claim_yields_only_to_an_equal_or_better_one() {
        assert_eq!(claim_score(0.0), 1.0);
        assert!((claim_score(100.0) - 0.5).abs() < 1e-6);
        let held = SeatClaim {
            claimant: 7,
            score: claim_score(25.0),
            hold: CLAIM_HOLD,
        };
        assert!(claim_stands(None, 1, 0.1));
        assert!(claim_stands(Some(&held), 7, 0.0), "the holder renews it");
        assert!(!claim_stands(Some(&held), 8, claim_score(36.0)));
        assert!(claim_stands(Some(&held), 8, claim_score(25.0)));
        assert!(claim_stands(Some(&held), 8, claim_score(4.0)));
    }

    /// The lines are raised 1 m (the seat's always), and only something
    /// other than the vehicle on them blocks the entrance; a dive
    /// entrance never is (0x8229ADE8).
    #[test]
    fn an_entrance_is_blocked_by_anything_but_its_vehicle() {
        let [a, b] = block_lines(Vec3::ZERO, Vec3::X, Vec3::new(2.0, 0.5, 0.0), true);
        assert_eq!(a, (Vec3::Y, Vec3::new(1.0, 1.0, 0.0)));
        assert_eq!(b, (Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 1.5, 0.0)));
        let [a, _] = block_lines(Vec3::ZERO, Vec3::X, Vec3::ZERO, false);
        assert_eq!(a, (Vec3::ZERO, Vec3::X));
        let p = EntranceParams::default();
        assert!(!entrance_blocked(
            &p,
            [LineHit::Nothing, LineHit::OwnVehicle]
        ));
        assert!(entrance_blocked(&p, [LineHit::Other, LineHit::Nothing]));
        assert!(entrance_blocked(&p, [LineHit::OwnVehicle, LineHit::Other]));
        let dive = EntranceParams {
            use_dive: true,
            ..p
        };
        assert!(!entrance_blocked(&dive, [LineHit::Other, LineHit::Other]));
    }

    /// A switch is refused unseated, to a taken seat, or mid-move, in that
    /// order (0x822A6FF0).
    #[test]
    fn a_seat_switch_is_refused_as_the_360_refuses_it() {
        assert_eq!(may_switch(false, true, true), Err(SwitchRefused::NotSeated));
        assert_eq!(may_switch(true, true, true), Err(SwitchRefused::Taken));
        assert_eq!(may_switch(true, false, true), Err(SwitchRefused::Busy));
        assert_eq!(may_switch(true, false, false), Ok(()));
    }

    /// Boarding, ladder and speed-match exits take the vehicle's velocity
    /// (0x822A2648), and a vulnerable rider keeps its controller.
    #[test]
    fn outside_exits_and_vulnerable_riders() {
        let p = EntranceParams::default();
        assert!(!exit_takes_velocity(&p));
        for q in [
            EntranceParams {
                boarding: true,
                ..p
            },
            EntranceParams { ladder: true, ..p },
            EntranceParams {
                speed_match: true,
                ..p
            },
        ] {
            assert!(exit_takes_velocity(&q));
        }
    }
    #[test]
    fn the_driver_is_the_seat_marked_so_not_the_first_linked() {
        let (seats, entrances) = valiant();
        let p = choose(&seats, |s| s == DRIVER_TPL, rows, &entrances).unwrap();
        assert_eq!(p.seat, 0xd721_fc8c);
        assert_eq!(p.door, Some(0x8869_e876));
    }

    #[test]
    fn the_former_fixed_markers_are_the_front_right_seat_and_door() {
        // The beta placed her by `d6ebe292` and `688c4858`: in the data
        // those are `seat_front_right` and its entrance.
        let (seats, entrances) = valiant();
        let right = choose(&seats, |s| s == RIGHT_TPL, rows, &entrances).unwrap();
        assert_eq!(right.seat, 0xd6eb_e292);
        assert_eq!(right.door, Some(0x688c_4858));
        let driver = choose(&seats, |s| s == DRIVER_TPL, rows, &entrances).unwrap();
        assert_ne!(driver, right);
    }

    #[test]
    fn the_door_is_the_first_entrance_got_out_through() {
        // The Cigarette boat's driver gets in by `entrance_driver` (enter
        // only) and out by `exit_driver`.
        let seats = [SeatLinkRow {
            seat_template: DRIVER_TPL,
            hardpoint: Some(1),
        }];
        let entrances = [
            (name_hash("entrance_driver"), Some(10)),
            (name_hash("exit_driver"), Some(11)),
        ];
        let rows = |_| {
            vec![
                EntranceToSeatRow {
                    link_name: name_hash("entrance_driver"),
                    can_enter: true,
                    can_exit: false,
                },
                EntranceToSeatRow {
                    link_name: name_hash("exit_driver"),
                    can_enter: false,
                    can_exit: true,
                },
            ]
        };
        let p = choose(&seats, |_| true, rows, &entrances).unwrap();
        assert_eq!(p.door, Some(11));
    }

    #[test]
    fn a_link_name_given_twice_is_the_last_records() {
        // The Valiant's `EntranceLink` records as read (round PR3).
        let (seats, _) = valiant();
        let (driver, right) = (
            name_hash("entrance_driver"),
            name_hash("entrance_front_right"),
        );
        let entrances = [
            (driver, Some(0x688c_4858)),
            (right, Some(0x8869_e876)),
            (driver, Some(0x8869_e876)),
            (right, Some(0x688c_4858)),
        ];
        let p = choose(&seats, |s| s == DRIVER_TPL, rows, &entrances).unwrap();
        assert_eq!(p.door, Some(0x8869_e876));
    }

    #[test]
    fn a_gunner_seat_is_got_into_by_its_own_entrance() {
        // The M151's (from samples): the driver by `entrance_driver`, the
        // front passenger by the front right, the gunner by the rear.
        let mut gunner = seat("seat_gunner", false, &[("entrance_rear", true, true)]);
        gunner.gunner = true;
        let v = VehicleSeats {
            seats: vec![
                seat(
                    "seat_front_right",
                    false,
                    &[("entrance_front_right", true, true)],
                ),
                gunner,
                seat("seat_driver", true, &[("entrance_driver", true, true)]),
            ],
            entrances: ["entrance_driver", "entrance_front_right", "entrance_rear"]
                .iter()
                .map(|n| Entrance {
                    name: name_hash(n),
                    hardpoint: None,
                    params: EntranceParams::default(),
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(gunner_entrance(&v), Some((1, name_hash("entrance_rear"))));
        // Not by an entrance the vehicle hasn't, nor into one she can't use.
        let mut far = v.clone();
        far.entrances.pop();
        assert_eq!(gunner_entrance(&far), None);
        let mut barred = v.clone();
        barred.seats[1].player_use = false;
        assert_eq!(gunner_entrance(&barred), None);
        // A tank's driver also fires: not a gunner's seat.
        let mut tank = v.clone();
        tank.seats[1].driver = true;
        assert_eq!(gunner_entrance(&tank), None);
    }

    #[test]
    fn no_driver_seat_gives_nothing() {
        let (seats, entrances) = valiant();
        assert_eq!(choose(&seats, |_| false, rows, &entrances), None);
    }

    #[test]
    fn entrance_fields_are_the_ones_the_data_holds() {
        // The hijack round's entrance records: ffc54ecf the radius,
        // 292051f3 the flag set on tanks.
        assert_eq!(name_hash("UseDistance"), 0xffc5_4ecf);
        assert_eq!(name_hash("bHijackOnly"), 0x2920_51f3);
    }

    fn cand(vehicle: usize, d: f32, use_distance: f32) -> Candidate {
        Candidate {
            vehicle,
            distance_sq: d * d,
            use_distance,
            upright: true,
            offered: true,
        }
    }

    #[test]
    fn the_search_reaches_use_distance_and_a_metre() {
        let (eye, aim) = (Vec3::new(0.0, 1.6, -3.0), Vec3::Z);
        let at = |z: f32| Vec3::new(0.0, 0.0, z);
        // UseDistance 1 (cars): within 2 m, strictly.
        assert!(in_search(Vec3::ZERO, eye, aim, at(1.99), 1.0, SEARCH_PAD));
        assert!(!in_search(Vec3::ZERO, eye, aim, at(2.0), 1.0, SEARCH_PAD));
        // UseDistance 3 (a helicopter's): within 4 m.
        assert!(in_search(Vec3::ZERO, eye, aim, at(3.9), 3.0, SEARCH_PAD));
        // No use distance: never gathered.
        assert!(!in_search(Vec3::ZERO, eye, aim, at(0.1), 0.0, SEARCH_PAD));
        // Behind the camera: not gathered, however near her.
        assert!(!in_search(Vec3::ZERO, eye, aim, at(-3.5), 1.0, 10.0));
    }

    #[test]
    fn hijack_only_entrances_are_not_offered_to_walk_in() {
        let mut p = EntranceParams::default();
        assert!(offered(&p, true));
        assert!(!offered(&p, false));
        p.hijack_only = true;
        assert!(!offered(&p, true));
        p.hijack_only = false;
        p.ladder = true;
        assert!(offered(&p, false));
    }

    #[test]
    fn the_nearest_entrance_is_picked_a_tie_to_the_smaller_use_distance() {
        let c = [cand(0, 1.5, 1.0), cand(1, 0.8, 1.0), cand(2, 0.8, 0.5)];
        assert_eq!(pick(&c, None), Some(2));
        assert_eq!(pick(&c[..2], None), Some(1));
        assert_eq!(pick(&[], None), None);
    }

    #[test]
    fn the_last_used_vehicle_keeps_the_pick() {
        // Her last vehicle's entrance is farther, yet taken; a nearer one
        // of another vehicle after it does not replace it.
        let c = [cand(0, 0.5, 1.0), cand(7, 1.8, 1.0), cand(3, 0.2, 1.0)];
        assert_eq!(pick(&c, Some(7)), Some(1));
        // Within it, the nearer of its own entrances.
        let c = [cand(7, 1.8, 1.0), cand(7, 1.0, 1.0), cand(3, 0.2, 1.0)];
        assert_eq!(pick(&c, Some(7)), Some(1));
        // Not among those gathered: plain nearest.
        assert_eq!(pick(&c, Some(9)), Some(2));
    }

    #[test]
    fn a_tipped_or_refused_vehicle_is_not_got_into() {
        let mut tipped = cand(0, 0.1, 1.0);
        tipped.upright = false;
        let mut refused = cand(1, 0.2, 1.0);
        refused.offered = false;
        assert_eq!(pick(&[tipped, refused, cand(2, 1.9, 1.0)], None), Some(2));
    }

    /// An enclosed seat (`IsRiderInvisible`) hides its rider; others
    /// don't, and a seat the vehicle lacks hides no one.
    #[test]
    fn an_enclosed_seat_hides_its_rider() {
        let mut driver = seat("seat_driver", true, &[]);
        driver.flags.rider_invisible = true;
        let v = VehicleSeats {
            seats: vec![driver, seat("seat_gunner", false, &[])],
            entrances: Vec::new(),
            turrets: Vec::new(),
            couplings: Vec::new(),
            doors: Vec::new(),
        };
        assert!(v.hides_rider(None));
        assert!(v.hides_rider(Some(name_hash("seat_driver"))));
        assert!(!v.hides_rider(Some(name_hash("seat_gunner"))));
        assert!(!v.hides_rider(Some(name_hash("seat_rear"))));
    }

    fn seat(name: &str, driver: bool, rows: &[(&str, bool, bool)]) -> Seat {
        Seat {
            name: name_hash(name),
            hardpoint: Some(name_hash(name)),
            driver,
            gunner: false,
            hijackable: true,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: DEFAULT_DITCH_SPEED,
            die_action: Default::default(),
            rows: rows
                .iter()
                .map(|&(e, can_enter, can_exit)| EntranceToSeatRow {
                    link_name: name_hash(e),
                    can_enter,
                    can_exit,
                })
                .collect(),
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        }
    }

    /// A component of a synthetic template database: each of `records`, in
    /// file order, a template and the words of `fields`.
    fn component<'a>(
        name: &'a str,
        fields: &[u32],
        records: &[(u32, Vec<u32>)],
        data: &'a mut Vec<u8>,
    ) -> m2_assets::layer::Component<'a> {
        for (template, words) in records {
            assert_eq!(words.len(), fields.len());
            // A group of one template and its record.
            for w in [1, *template].iter().chain(words) {
                data.extend(w.to_le_bytes());
            }
        }
        m2_assets::layer::Component {
            name,
            hash: name_hash(name),
            version: 1,
            count: records.len() as u32,
            flags: 0,
            record_size: 4 * fields.len() as u32,
            fields: fields
                .iter()
                .enumerate()
                .map(|(i, &name_hash)| m2_assets::layer::Field {
                    ty: 5,
                    name_hash,
                    unk_0x08: 0,
                    offset: 4 * i as u16,
                    bit_shift: 0,
                    bit_width: 0,
                })
                .collect(),
            data,
            grouped: true,
        }
    }

    const BIKE: u32 = 0x8000_0001;
    const RIDER_SEAT: u32 = 0x8000_0002;
    const PILLION_SEAT: u32 = 0x8000_0003;
    /// A seat template whose rider she may not be.
    const BARRED_SEAT: u32 = 0x8000_0004;
    const SIDE: u32 = 0x8000_0005;
    /// An entrance template nobody walks in by.
    const HIJACK_SIDE: u32 = 0x8000_0006;

    /// The records of a made-up bike with a side to get on by each way: the
    /// rider's seat by `entrance_driver` on the left, the pillion's by
    /// `entrance_passenger_b` on the right, linked over to the rider's.
    struct Bike {
        seat_links: Vec<(u32, Vec<u32>)>,
        entrance_links: Vec<(u32, Vec<u32>)>,
        /// `bIsDriverSeat`, `bCanPlayerUse`.
        seats: Vec<(u32, Vec<u32>)>,
        /// Their `SeatDieAction`s, where not 0.
        die: HashMap<u32, u32>,
        /// `UseDistance` (a float's bits), `bHijackOnly`.
        entrances: Vec<(u32, Vec<u32>)>,
        /// `EntranceLinkName`, `CanEnter`, `CanExit`.
        rows: Vec<(u32, Vec<u32>)>,
    }

    impl Bike {
        fn new() -> Self {
            let h = name_hash;
            let near = 1.0f32.to_bits();
            Self {
                seat_links: vec![
                    (BIKE, vec![RIDER_SEAT, h("seat_driver"), 1]),
                    (BIKE, vec![PILLION_SEAT, h("seat_passenger"), 2]),
                ],
                entrance_links: vec![
                    (BIKE, vec![SIDE, h("entrance_driver"), 3]),
                    (BIKE, vec![SIDE, h("entrance_passenger_b"), 4]),
                ],
                seats: vec![
                    (RIDER_SEAT, vec![1, 1]),
                    (PILLION_SEAT, vec![0, 1]),
                    (BARRED_SEAT, vec![0, 0]),
                ],
                die: HashMap::new(),
                entrances: vec![(SIDE, vec![near, 0]), (HIJACK_SIDE, vec![near, 1])],
                rows: vec![
                    (RIDER_SEAT, vec![h("entrance_driver"), 1, 1]),
                    (PILLION_SEAT, vec![h("entrance_passenger_b"), 1, 1]),
                    (BARRED_SEAT, vec![h("entrance_passenger_b"), 1, 1]),
                ],
            }
        }

        fn with<T>(&self, read: impl FnOnce(&Layer<'_>) -> T) -> T {
            let h = name_hash;
            let mut data: [Vec<u8>; 6] = Default::default();
            let [a, b, c, d, e, f] = &mut data;
            let link = [LINK, h("Name"), h("Hardpoint")];
            let die = |t: u32| self.die.get(&t).copied().unwrap_or(0);
            let seats: Vec<_> = self
                .seats
                .iter()
                .map(|(t, w)| (*t, [&w[..], &[die(*t)]].concat()))
                .collect();
            read(&Layer {
                header: [0, 0],
                enums: &[],
                components: vec![
                    component("SeatLink", &link, &self.seat_links, a),
                    component("EntranceLink", &link, &self.entrance_links, b),
                    component(
                        "SeatParameters",
                        &[h("bIsDriverSeat"), h("bCanPlayerUse"), h("SeatDieAction")],
                        &seats,
                        c,
                    ),
                    component(
                        "EntranceParameters",
                        &[h("UseDistance"), h("bHijackOnly")],
                        &self.entrances,
                        d,
                    ),
                    component(
                        "EntranceToSeat",
                        &[h("EntranceLinkName"), h("CanEnter"), h("CanExit")],
                        &self.rows,
                        e,
                    ),
                    component(
                        "SeatToSeat",
                        &[h("SeatLinkName")],
                        &[(PILLION_SEAT, vec![h("seat_driver")])],
                        f,
                    ),
                ],
                flgt: 0,
                flags: &[],
                uniq: &[],
            })
        }

        fn read(&self) -> VehicleSeats {
            self.with(|db| read_vehicles(db).remove(&BIKE).unwrap())
        }
    }

    /// Whether she drives `v` in the end, got on by its left and its right:
    /// the seat the entrance gives, then the slide over to the bars.
    fn rides_from(v: &VehicleSeats) -> [bool; 2] {
        ["entrance_driver", "entrance_passenger_b"].map(|e| {
            let open = v
                .entrance(name_hash(e))
                .is_some_and(|e| offered(&e.params, true));
            open && seat_for_entrance(&v.seats, name_hash(e), |_| false).is_some_and(|i| {
                Some(i) == v.driver()
                    || matches!(
                        slide_over(&v.seats, i, false, None, false),
                        SlideOver::Slide { to, .. } if Some(to) == v.driver()
                    )
            })
        })
    }

    // `SeatDieAction` (0x82287EC0): 0 or none, the clip and gone; 1, the
    // clip and a limp body; 2, a limp body at once; more, nothing.
    #[test]
    fn a_seat_says_what_becomes_of_its_dead_rider() {
        let mut b = Bike::new();
        b.die.insert(PILLION_SEAT, 1);
        let v = b.read();
        assert_eq!(v.seats[0].die_action, DieAction::AnimThenDisappear);
        assert_eq!(v.seats[1].die_action, DieAction::AnimThenRagdoll);
        let all: Vec<_> = (0..4)
            .map(DieAction::from_word)
            .map(|a| (a.plays(), a.leaves_body()))
            .collect();
        assert_eq!(
            all,
            [
                (Some("Die"), false),
                (Some("DieAnimatedRagdoll"), true),
                (None, true),
                (None, false)
            ]
        );
    }

    /// The play log's name for the Chopper's right side (2026-12-26).
    #[test]
    fn the_choppers_right_side_is_the_pillions_second_entrance() {
        assert_eq!(name_hash("entrance_passenger_b"), 0x28cc_a449);
    }

    #[test]
    fn a_two_sided_bike_is_got_on_from_either_side() {
        assert_eq!(rides_from(&Bike::new().read()), [true, true]);
    }

    // The store behind `SeatParameters` (0x823DB988) keeps an object's last
    // record. Read by its first, the pillion's seat was barred to her and
    // the bike's right side gave her no seat.
    #[test]
    fn a_seats_last_parameters_say_whether_she_may_use_it() {
        let mut b = Bike::new();
        b.seats.insert(0, (PILLION_SEAT, vec![0, 0]));
        assert_eq!(rides_from(&b.read()), [true, true]);
        // The other way round she may not.
        let mut b = Bike::new();
        b.seats.push((PILLION_SEAT, vec![0, 0]));
        assert_eq!(rides_from(&b.read()), [true, false]);
    }

    // 0x823D9E10: a `SeatLink` named again moves its seat but keeps the
    // template first linked, and the bike has one seat of the name.
    #[test]
    fn a_seat_linked_again_keeps_its_first_template() {
        let mut b = Bike::new();
        b.seat_links
            .push((BIKE, vec![BARRED_SEAT, name_hash("seat_passenger"), 9]));
        let v = b.read();
        assert_eq!(v.seats.len(), 2);
        assert_eq!(v.seats[1].hardpoint, Some(9));
        assert!(v.seats[1].player_use);
        assert_eq!(rides_from(&v), [true, true]);
        let drawn = b.with(|db| crate::hijack::seat_links(db).remove(&BIKE).unwrap());
        assert_eq!(drawn[1], (name_hash("seat_passenger"), Some(9)));
        assert_eq!(drawn.len(), 2);
    }

    // The same of an entrance: placed by its last record (the Valiant's
    // doors), with its first template's parameters.
    #[test]
    fn an_entrance_linked_again_moves_and_keeps_its_first_template() {
        let mut b = Bike::new();
        let right = name_hash("entrance_passenger_b");
        b.entrance_links.push((BIKE, vec![HIJACK_SIDE, right, 8]));
        let v = b.read();
        assert_eq!(v.entrances.len(), 2);
        assert_eq!(v.entrance(right).unwrap().hardpoint, Some(8));
        assert_eq!(rides_from(&v), [true, true]);
    }

    // `EntranceParameters` are the last record's, and an `EntranceToSeat`
    // row given again for an entrance replaces the first.
    #[test]
    fn an_entrances_last_parameters_and_row_stand() {
        let mut b = Bike::new();
        b.entrances.insert(0, (SIDE, vec![0, 1]));
        assert_eq!(rides_from(&b.read()), [true, true]);
        let mut b = Bike::new();
        let left = name_hash("entrance_driver");
        b.rows.push((RIDER_SEAT, vec![left, 0, 1]));
        let v = b.read();
        assert_eq!(v.seats[0].rows.len(), 1);
        assert_eq!(rides_from(&v), [false, true]);
        let p = b.with(|db| read(db)[&BIKE]);
        assert_eq!((p.seat, p.door), (1, Some(3)));
    }

    #[test]
    fn a_rider_set_out_stays_lands_or_falls_by_height() {
        // 0x822A23F8: 0.1 and 3 m over the ground are the bounds.
        assert_eq!(set_down(10.05, Some(10.0)), SetDown::Stay);
        assert_eq!(set_down(10.1, Some(10.0)), SetDown::Ground(10.0));
        assert_eq!(set_down(12.9, Some(10.0)), SetDown::Ground(10.0));
        assert_eq!(set_down(13.0, Some(10.0)), SetDown::Fall);
        // Under the ground: put on it. No ground: a fall.
        assert_eq!(set_down(9.5, Some(10.0)), SetDown::Ground(10.0));
        assert_eq!(set_down(9.5, None), SetDown::Fall);
        // A soldier delivery's riders before this: made 36 m up.
        assert_eq!(set_down(46.07, Some(10.0)), SetDown::Fall);
    }

    #[test]
    fn the_scripts_passengers_take_the_passenger_seats_in_turn() {
        let v = VehicleSeats {
            seats: vec![
                seat("seat_driver", true, &[("entrance_left", true, true)]),
                seat("seat_p1", false, &[("entrance_left", true, true)]),
                seat("seat_p2", false, &[("entrance_right", true, true)]),
            ],
            ..Default::default()
        };
        assert_eq!(v.passenger_seat(0), Some(1));
        assert_eq!(v.passenger_seat(1), Some(2));
        // More riders than seats: round again.
        assert_eq!(v.passenger_seat(2), Some(1));
        let none = VehicleSeats {
            seats: vec![seat("seat_driver", true, &[])],
            ..Default::default()
        };
        assert_eq!(none.passenger_seat(0), None);
    }

    /// The M151 .50 Cal's seats as read (round 1, `seats_by_vehicle`):
    /// front right (linked over to the driver's), the rear gunner's, the
    /// driver's.
    fn m151() -> Vec<Seat> {
        let mut right = seat(
            "seat_front_right",
            false,
            &[("entrance_front_right", true, true)],
        );
        right.links = vec![name_hash("seat_driver")];
        let mut gunner = seat(
            "seat_gunner_rearcenter",
            false,
            &[("entrance_gunner", true, true)],
        );
        gunner.gunner = true;
        gunner.hijackable = false;
        let driver = seat("seat_driver", true, &[("entrance_driver", true, true)]);
        vec![right, gunner, driver]
    }

    /// `Damage_ApplyToHealth` (0x822889F8): riding keeps her from damage
    /// unless her seat is `bIsPlayerVulnerable`; a vehicle without seat
    /// data keeps her too; on foot nothing does.
    #[test]
    fn a_player_riding_is_hurt_only_in_a_player_vulnerable_seat() {
        let mut open = seat("seat_gunner", false, &[]);
        let closed = seat("seat_driver", true, &[]);
        assert!(shields_player(true, Some(&closed)));
        assert!(shields_player(true, None));
        open.flags.player_vulnerable = true;
        assert!(!shields_player(true, Some(&open)));
        assert!(!shields_player(false, None));
        assert!(!shields_player(false, Some(&closed)));
    }

    #[test]
    fn a_seat_drives_guns_or_rides() {
        let s = m151();
        let roles: Vec<Role> = s.iter().map(Seat::role).collect();
        assert_eq!(roles, [Role::Passenger, Role::Gunner, Role::Driver]);
        // A tank's driver's seat is a gunner's too: it drives.
        let mut tank = seat("seat_driver", true, &[]);
        tank.gunner = true;
        assert_eq!(tank.role(), Role::Driver);
    }

    #[test]
    fn a_rider_of_another_side_is_hijacked_from_a_hijackable_seat() {
        let s = m151();
        let e = name_hash;
        // The driver's door, its seat taken by a soldier of another side.
        assert_eq!(hijack_seat(&s, e("entrance_driver"), |i| i == 2), Some(2));
        // The same rider of her own side: no way in.
        assert_eq!(hijack_seat(&s, e("entrance_driver"), |_| false), None);
        // The rear gunner's seat isn't hijackable.
        assert_eq!(hijack_seat(&s, e("entrance_gunner"), |_| true), None);
    }

    const HOSTILE: DriverRider = DriverRider {
        player: false,
        friendly: false,
    };
    const FRIEND: DriverRider = DriverRider {
        player: false,
        friendly: true,
    };

    #[test]
    fn from_the_front_passenger_seat_she_slides_over_to_drive() {
        let s = m151();
        let slide = |driver_out| SlideOver::Slide { to: 2, driver_out };
        assert_eq!(slide_over(&s, 0, true, None, false), slide(false));
        // A driver, friend or foe, is put out first.
        assert_eq!(slide_over(&s, 0, true, Some(HOSTILE), false), slide(true));
        assert_eq!(slide_over(&s, 0, true, Some(FRIEND), false), slide(true));
        // Not past another player, nor a driver of something not a car or
        // truck; nobody driving, any vehicle.
        let player = DriverRider {
            player: true,
            friendly: true,
        };
        assert!(matches!(
            slide_over(&s, 0, true, Some(player), false),
            SlideOver::Stay(_)
        ));
        assert!(matches!(
            slide_over(&s, 0, false, Some(HOSTILE), false),
            SlideOver::Stay(_)
        ));
        assert_eq!(slide_over(&s, 0, false, None, false), slide(false));
        assert!(matches!(
            slide_over(&s, 0, true, None, true),
            SlideOver::Stay(_)
        ));
    }

    #[test]
    fn a_gunner_stays_at_the_gun_unless_a_foe_drives() {
        let mut s = m151();
        // Nobody driving, or a friend: she stays at the gun.
        assert!(matches!(
            slide_over(&s, 1, true, None, false),
            SlideOver::Stay(_)
        ));
        assert!(matches!(
            slide_over(&s, 1, true, Some(FRIEND), false),
            SlideOver::Stay(_)
        ));
        // A foe driving: only over a link to the driver's seat, which the
        // M151's gunner's seat hasn't.
        assert!(matches!(
            slide_over(&s, 1, true, Some(HOSTILE), false),
            SlideOver::Stay(_)
        ));
        s[1].links = vec![name_hash("seat_driver")];
        assert_eq!(
            slide_over(&s, 1, true, Some(HOSTILE), false),
            SlideOver::Slide {
                to: 2,
                driver_out: true
            }
        );
        // At the wheel already, nothing.
        assert!(matches!(
            slide_over(&s, 2, true, None, false),
            SlideOver::Stay(_)
        ));
    }

    #[test]
    fn a_transfer_goes_over_a_link_to_a_free_seat() {
        let s = m151();
        assert_eq!(transfer_to(&s, 0, |_| false), Some(2));
        assert_eq!(transfer_to(&s, 0, |i| i == 2), None);
        assert_eq!(transfer_to(&s, 1, |_| false), None);
    }

    #[test]
    fn the_seat_is_the_first_free_one_the_entrance_leads_to() {
        // An M1A2's driver and gunner hatches.
        let seats = [
            seat("seat_driver", true, &[("entrance_driver", true, true)]),
            seat("seat_gunner", false, &[("entrance_gunner", true, true)]),
            seat("seat_rider", false, &[("entrance_gunner", true, false)]),
        ];
        let e = |n| name_hash(n);
        assert_eq!(
            seat_for_entrance(&seats, e("entrance_driver"), |_| false),
            Some(0)
        );
        assert_eq!(
            seat_for_entrance(&seats, e("entrance_gunner"), |_| false),
            Some(1)
        );
        assert_eq!(
            seat_for_entrance(&seats, e("entrance_gunner"), |i| i == 1),
            Some(2)
        );
        assert_eq!(
            seat_for_entrance(&seats, e("entrance_driver"), |i| i == 0),
            None
        );
        let mut barred = seats.clone();
        barred[0].player_use = false;
        assert_eq!(
            seat_for_entrance(&barred, e("entrance_driver"), |_| false),
            None
        );
    }

    #[test]
    fn swimming_she_is_offered_a_boat_from_afar_and_dives_for_it() {
        let p = EntranceParams {
            long_search: true,
            use_dive: true,
            ..EntranceParams::default()
        };
        assert_eq!(search_pad(&p, true, true), 25.0);
        assert_eq!(search_pad(&p, false, true), SEARCH_PAD);
        assert_eq!(search_pad(&p, true, false), SEARCH_PAD);
        assert!(dives(&p, true, true, 3.0));
        assert!(!dives(&p, true, true, 2.99));
        assert!(!dives(&p, false, true, 10.0));
        let plain = EntranceParams::default();
        assert!(!dives(&plain, true, true, 10.0));
        assert_eq!(name_hash("bUseDive"), 0xdcc5_0074);
    }

    #[test]
    fn the_clear_point_search_tries_the_front_corners_first() {
        let p = clear_points(Vec3::new(10.0, 1.0, 0.0), 0.0, 2.5);
        // 4 m out: front corners, back corners, sides, behind, ahead.
        let d = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!(p[0].abs_diff_eq(Vec3::new(10.0 + d, 1.0, d), 1e-5));
        assert!(p[1].abs_diff_eq(Vec3::new(10.0 - d, 1.0, d), 1e-5));
        assert!(p[6].abs_diff_eq(Vec3::new(10.0, 1.0, -4.0), 1e-4));
        assert!(p[7].abs_diff_eq(Vec3::new(10.0, 1.0, 4.0), 1e-5));
    }

    #[test]
    fn a_seat_is_left_by_its_first_exit_entrance() {
        let v = VehicleSeats {
            seats: vec![seat(
                "seat_driver",
                true,
                &[
                    ("entrance_driver", true, false),
                    ("exit_driver", false, true),
                ],
            )],
            entrances: vec![
                Entrance {
                    name: name_hash("entrance_driver"),
                    hardpoint: Some(10),
                    params: EntranceParams::default(),
                },
                Entrance {
                    name: name_hash("exit_driver"),
                    hardpoint: Some(11),
                    params: EntranceParams::default(),
                },
            ],
            turrets: Vec::new(),
            couplings: Vec::new(),
            doors: Vec::new(),
        };
        assert_eq!(v.driver(), Some(0));
        assert_eq!(v.exit_of(0).and_then(|e| e.hardpoint), Some(11));
    }

    #[test]
    fn the_exit_kind_follows_speed_attitude_and_room() {
        let car = seat("seat_driver", true, &[]);
        let mut bike = car.clone();
        bike.toss_speed = 15.0;
        let plain = EntranceParams::default();
        let k = |s: &Seat, speed, airborne, up, blocked| {
            exit_kind(Some(s), Some(&plain), speed, 0.0, airborne, up, blocked)
        };
        assert_eq!(k(&car, 0.0, false, 1.0, false), ExitKind::Animated);
        assert_eq!(k(&car, 5.0, false, 1.0, false), ExitKind::Animated);
        assert_eq!(k(&car, 5.01, false, 1.0, false), ExitKind::Ditch);
        // A bike at speed ditches like a car: its toss is a crash's.
        assert_eq!(k(&bike, 15.01, false, 1.0, false), ExitKind::Ditch);
        assert_eq!(k(&bike, 17.5, false, 1.0, false), ExitKind::Ditch);
        let j = |jolt| exit_kind(Some(&bike), Some(&plain), 17.5, jolt, false, 1.0, false);
        assert_eq!(j(15.0), ExitKind::Ditch);
        assert_eq!(j(15.01), ExitKind::Toss);
        assert!(!car.tosses_at(100.0), "no TossSpeedChange, no toss");
        // Xenia (knockdown-time.md): the Chopper (15) crashing threw her at
        // |dv| 18.34 and 21.08 m/s in an update; a Phoenix (no
        // TossSpeedChange) going 23.1 -> 5.5 m/s (|dv| 28.58) kept her in.
        assert!(bike.tosses_at(18.34) && bike.tosses_at(21.08));
        assert!(!car.tosses_at(28.58));
        assert_eq!(
            exit_kind(Some(&car), Some(&plain), 5.5, 28.58, false, 1.0, false),
            ExitKind::Ditch
        );
        assert_eq!(k(&car, 0.0, true, 1.0, false), ExitKind::Ditch);
        assert_eq!(k(&car, 0.0, false, 0.49, false), ExitKind::Crawl);
        assert_eq!(k(&car, 0.0, false, 0.49, true), ExitKind::Crawl);
        assert_eq!(k(&car, 0.0, false, 0.5, true), ExitKind::Snap);
        // A speed-match entrance (boats' boarding) skips the speeds.
        let deck = EntranceParams {
            speed_match: true,
            ..plain
        };
        assert_eq!(
            exit_kind(Some(&car), Some(&deck), 20.0, 40.0, false, 1.0, false),
            ExitKind::Animated
        );
        // No seat data: the 5 m/s default.
        assert_eq!(
            exit_kind(None, None, 6.0, 0.0, false, 1.0, false),
            ExitKind::Ditch
        );
    }

    #[test]
    fn a_ditch_pushes_her_forward_up_and_out() {
        let v = ditch_velocity(Vec3::Z * 20.0, Vec3::X * 3.0);
        assert!((v - Vec3::new(1.5, 1.5, 2.0)).length() < 1e-6);
    }

    #[test]
    fn an_exit_naming_no_entrance_of_the_vehicle_gives_no_door() {
        let (seats, _) = valiant();
        let p = choose(&seats, |s| s == DRIVER_TPL, rows, &[]).unwrap();
        assert_eq!(p.door, None);
    }
}
