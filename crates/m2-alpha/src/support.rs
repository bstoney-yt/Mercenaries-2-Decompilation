//! Support: what Fiona's contacts send at her call. In the first contract
//! both gates fall to a Satellite Guided Bomb (rounds 93 and 94 looked at
//! the videos, the PC's, Xbox 360's and PS3's alike): the support box
//! shows it ("1 FREE"); used from the support menu, she takes up the
//! satellite designator and at once looks down through the satellite over
//! where she stands, moves the view over the target and confirms. A timing
//! wheel turns, and a press with its needle in each of its two grey wedges
//! sends the bomb. About seven seconds later it lands where the view was
//! confirmed: a flash that fills the screen (the blast's own script
//! whitening the light, [`m2_game::atmosphere_script`]), and a blast that
//! brings the gate and its wall down.
//!
//! The scripts call it `mrxsatelliteguidedbomb`: the designator's script
//! (`MrxSupportDesignatorSatellite`) runs the view, the satellite
//! interface's (`mrxguisatellite`) its wheel, and the bomb is a "Smart
//! Bomb Projectile" (the JDAM) whose blast is "Explosion (Airstike Bomb)"
//! (80008e3f: 20 m, 100 damage, a camera shake of 10 for 1.7 s) with its
//! frag "Explosion (Airstrike Frag)" (8000a3df: 50 m, 300) and, 2 s on,
//! "Explosion (Airstike Bomb Final Strike)" (8000af7d: 2 m, 500); see
//! [`crate::combat::Combat::bomb`]. The designator is the template
//! "Satellite Designator" (800052f3, model global_weapon_detonator).
//!
//! The first contract's script gives the bomb free
//! (`MrxSupportData.AddFreebie("VzaCon01_SatBomb", ...)`) once she has
//! opened and closed her PDA at the first gate, and again at the second,
//! and hears the call's steps ([`Support::posts`]) as the satellite
//! interface posts them. With the scripts running the bomb is theirs: in
//! her stock ([`Support::stock`]), called in by them, its designator
//! handed back ([`Support::equip`]) to open the view and the wheel here,
//! the confirmed spot given to their support manager
//! ([`Support::designated`]), and `MrxSatelliteGuidedBomb` flies the
//! Tucano over, plays its line, drops the "Smart Bomb Projectile" and blips
//! it red on the radar. The alpha's own bomb ([`Kind::SatelliteBomb`],
//! [`Support::grant`]) is left for play without the scripts. Should they
//! never give one while a gate stands, theirs is asked for after a while
//! ([`Support::fallback`]; Invented).
//!
//! From the 360 code: the view's field of view is the engine's default
//! camera's ([`default_fov_y`]: 142 m of ground from top to bottom at 16:9
//! from 170 m up, where the video below was read as about 110 m).
//!
//! Measured in the Xbox 360 video (round 94): the view shows about 110 m
//! of ground from top to bottom, moves about 5 m/s and opens over where
//! she stands; the view goes back to her a fifth of a second after the
//! second press, and the bomb lands 7 s after that. From the scripts
//! (round 95): the satellite looks down from 170 m over her and the view
//! goes no further than 100 m from her; the wheel opens for half a second,
//! then its needle goes round from the top, the first time in a second and
//! each time after a fifth longer (to at most 7 s); its wedges (the bomb's
//! script sets them) are the quarter turns about the bottom and the top; a
//! press counts up to a tenth of a second after the needle has left a
//! wedge, and a press outside one undoes those made.

use std::f32::consts::{PI, TAU};

use m2_math::glam::{Mat4, Vec2, Vec3};
use m2_render::View;

use crate::combat::Trigger;
use crate::player::Intent;

/// The satellite looks down from this high over the ground she stands on
/// (metres); near and far planes (metres).
const SAT_HEIGHT: f32 = 170.0;

/// The engine's default camera field of view, radians (55 degrees): the
/// width of the view on a 4:3 screen. From the 360 code: the default
/// camera settings (`0x821B6148`: near 0.2, far 2400, this), which the map
/// mode's camera copies and never changes.
pub const DEFAULT_FOV: f32 = 0.959_749_94;

/// The default camera's vertical field of view on a screen `aspect` wide
/// for its height, radians.
///
/// From the 360 code, the projection the engine builds from the default
/// settings (`0x8234EF98`, into the matrix builder `0x82569080`): the
/// half angle is the field of view times 0.75 times the screen's aspect
/// (4/3 or 16/9), halved; the view's half width at distance 1 is that
/// angle's tangent, and its half height the tangent over the aspect. So
/// the 55 degrees are the width at 4:3 (42.7 up and down); at 16:9 the
/// angle itself is widened to 73.3 degrees across, 45.4 up and down. The
/// 360 has those two aspects only; here any aspect goes through the same
/// rule.
pub fn default_fov_y(aspect: f32) -> f32 {
    let half = DEFAULT_FOV * 0.75 * aspect / 2.0;
    2.0 * (half.tan() / aspect).atan()
}
const SAT_NEAR: f32 = 5.0;
const SAT_FAR: f32 = 3000.0;
/// The view goes no further than this from her (metres; the scripts'
/// `nRadius`). The mouse leaves it be: on the PC it moves with W A S D
/// (the owner's play of the PC game).
pub const VIEW_REACH: f32 = 100.0;
/// Whether health gone from `before` to `now` since the last tick calls a
/// designation off.
///
/// From the 360 code, the map mode's update (`0x82441DD8`): it reads the
/// damage events on her character since its last update and cancels (as
/// the cancel button does) on one whose amount is above 0.5; smaller
/// ones leave the view up. Here the health lost in a tick stands for the
/// event's amount.
///
/// Only the satellite's view: the laser is a gun in her hands, and its
/// update (`0x823911F0`) looks at no damage. What takes a designator away
/// (`0x82290D18`) is called as the laser goes off after its lock, as she
/// gets into a seat (`0x822819D0`), by the scripts
/// (`Airstrike.RemoveDesignator`) and to match a co-op partner's kit
/// (`0x824A1130`), not on a hit.
pub fn hit_cancels(before: f32, now: f32) -> bool {
    before - now > 0.5
}

/// How fast the view moves with the keys or the stick pushed all the way
/// (m/s), its camera `height` metres up (its place's own height, not the
/// height over the ground).
///
/// From the 360 code, the map mode camera's update (`0x824C6740`): each
/// of its three inputs (-1 to 1: the two pans and the zoom, as its
/// controller `0x824322D0` posts them from the pad) moves it by the input
/// times its speed (24, set by its constructor `0x824373B0`) times its
/// height, kept between 100 and 2000, times 0.01, a second. So the higher
/// the view the faster it moves: 40.8 m/s from 170 m up.
fn view_speed(height: f32) -> f32 {
    24.0 * height.clamp(100.0, 2000.0) * 0.01
}

/// Where the view is after a step's move `moved` from `at`, `centre` the
/// place it opened over. From the 360 code (the same update): a move that
/// would take it further than the radius from there is not made at all
/// (the view stops; it does not slide along the edge).
fn view_moved(at: Vec2, moved: Vec2, centre: Vec2) -> Vec2 {
    if (at + moved).distance_squared(centre) > VIEW_REACH * VIEW_REACH {
        at
    } else {
        at + moved
    }
}
/// The designator comes up this long before the view opens (seconds; the
/// videos: a moment, up to a second).
const EQUIP_TIME: f32 = 0.5;
/// The timing wheel opens over this long before its needle starts
/// (seconds). The needle goes round clockwise from the top in this long
/// the first time, each time after this many times as long, to at most
/// this long (seconds); a press this long after it has left a wedge still
/// counts (seconds).
const WHEEL_OPEN: f32 = 0.5;
const FIRST_LAP: f32 = 1.0;
const LAP_GROWTH: f32 = 1.2;
const LAST_LAP: f32 = 7.0;
const LATE_PRESS: f32 = 0.1;
/// The view moved this far from where it was as the needle started
/// (metres) puts the wheel away.
const WHEEL_MOVE: f32 = 5.0;
/// The wedges' middles, radians clockwise from the top (the bomb's script:
/// from 135 to 225 degrees, and from -45 to 45), each reaching this far
/// either side.
pub const SECTORS: [f32; 2] = [PI, 0.0];
pub const WEDGE: f32 = PI / 4.0;
/// A press's check or cross shows this long (seconds); after the last
/// check the view goes back to her this long after.
const MARK_SHOWS: f32 = 0.3;
const CHECK_SHOWS: f32 = 0.2;
/// The bomb lands this long after the last press (seconds), and its final
/// strike this long after (the template's TimerResponse).
const FALL_TIME: f32 = 7.2;
const FINAL_AFTER: f32 = 2.0;
/// The bomb's explosion template's `CameraShake` (`fx_Explosion_HugeOil`:
/// `Type` 0, `Amplitude` 10, `Duration` 1.7; from samples): a timed shake
/// of its own duration on the camera's second bank
/// ([`m2_engine::camera_shake`]).
pub const SHAKE_TIME: f32 = 1.7;
pub const SHAKE_AMPLITUDE: f32 = 10.0;
pub const SHAKE_TYPE: u32 = 0;
/// With a target only a strike brings down marked and nothing to call
/// one with, one is given her free after this long (seconds), lest she be
/// stuck: the scripts give it themselves well before.
pub const FALLBACK_AFTER: f32 = 90.0;

/// The events the satellite interface posts for the scripts
/// (`mrxguisatellite`): the view opened, the wheel's needle started, a
/// press in a wedge or out of one, and the view closed with a target sent
/// or without.
pub const TARGETTING_START: &str = "Satellite Targetting Start";
pub const MINIGAME_START: &str = "Satellite Minigame Start";
pub const SECTOR_HIT: &str = "Satellite Minigame Sector Hit";
pub const SECTOR_MISS: &str = "Satellite Minigame Sector Miss";
pub const TARGETTING_SUCCESS: &str = "Satellite Targetting Success";
pub const TARGETTING_CANCELLED: &str = "Satellite Targetting Cancelled";
/// The interface sounds the satellite's timing wheel cues
/// (`mrxguisatellitelayout`): as it pops up, as the needle enters a wedge,
/// and on a press in a wedge or out of one.
pub const CUE_POPUP: &str = "ui_SatDes_Circular_PopUp";
pub const CUE_BEEP: &str = "ui_SatDes_Circular_Beep";
pub const CUE_CORRECT: &str = "ui_SatDes_Circular_Timing_Correct";
pub const CUE_FAIL: &str = "ui_SatDes_Circular_Timing_Fail";
/// The PDA opened and closed, as the scripts hear it.
pub const PDA_OPEN: &str = "PDA Open";
pub const PDA_CLOSE: &str = "PDA Close";
/// The PDA map's beacon set, with its `nX`, `nY` (`MrxGuiPda.HandleMarkerUpdate`).
pub const GPS_BEACON_SET: &str = "GPS Beacon Set";

/// The support items there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The Satellite Guided Bomb, called with the satellite designator.
    SatelliteBomb,
}

impl Kind {
    /// As the support box names it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::SatelliteBomb => "Satellite Guided Bomb",
        }
    }

    /// How it is called in, as the support box says under it.
    pub fn method(self) -> &'static str {
        match self {
            Kind::SatelliteBomb => "Satellite",
        }
    }

    /// The template of what she calls it with.
    pub fn designator(self) -> &'static str {
        match self {
            Kind::SatelliteBomb => "Satellite Designator",
        }
    }

    /// The item a free support item of the scripts' is
    /// (`MrxSupportData.AddFreebie`'s key: the first contract's
    /// `"VzaCon01_SatBomb"`).
    pub fn from_freebie(key: &str) -> Option<Kind> {
        key.to_ascii_lowercase()
            .contains("satbomb")
            .then_some(Kind::SatelliteBomb)
    }
}

/// An item of the scripts' catalogue she holds, bought in a shop or given
/// free ([`m2_game::support::SupportItem`]): the support menu lists them
/// after her own [`Item`]s, and calling one in is the scripts' to carry
/// out (they hand her its designator).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stocked {
    /// Its key in the catalogue (`"clusterbomb"`).
    pub key: String,
    /// As the support box names it, and how it is called in (the
    /// designator's kind: `"Smoke"`, `"Laser"`).
    pub name: String,
    pub method: String,
    pub count: u32,
    pub free: bool,
    /// The scripts hold no count for it (`AddFreebie` found "no quantity to
    /// add"): `count` is then 1, only to keep it on the menu.
    pub uncounted: bool,
    /// `nCashCost` and `nFuelCost`, as the catalogue has them.
    pub cash: u32,
    pub fuel: u32,
    /// The recruit it needs is out (`"Copter"`): the scripts will refuse it
    /// ([`m2_game::support::busy_recruit`]).
    pub busy: Option<String>,
}

/// The game's own "denied" line, in the red the scripts give it
/// (`MrxSupport.DenialMessage`): all the message box says of a mark turned
/// down where it lies.
///
/// Invented: that the reason is left out. The scripts hand
/// `DenialMessage` a key for it ("basic", "medium", "jammer"), and how, or
/// whether, they word that for the player has not been read; the key itself
/// is no text for her, so it goes to the console only.
pub const DENIED: &str = "[red][PDA.Support.denied.denied]";

/// What the message box says of a support call refused before it starts,
/// `what` the item's name and `busy` the recruit who is out.
///
/// Invented: that it is said, in the way of the scripts' own denials
/// ([`DENIED`]). The port's scripts only `print` it ("Copter
/// unavailable!", whose words are taken here); what the 360 shows is not
/// known.
pub fn refusal(what: &str, busy: Option<&str>) -> String {
    let line = format!("{DENIED} {what}");
    match busy {
        Some(who) => format!("{line}: {who} unavailable"),
        None => line,
    }
}

/// How a designator the scripts hand her is aimed, rather than thrown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    /// Through the satellite's view, as her own bomb's: the spot under
    /// the view's middle, confirmed with fire or the use key.
    Satellite,
    /// With the laser: the point under the crosshair, held on it with
    /// fire for [`LASE_TIME`].
    Laser,
}

impl Aim {
    /// How a designator of kind `kind` (`"Laser Designator"`) is aimed;
    /// `None` for the thrown ones (smoke, flares, beacons).
    pub fn of(kind: &str) -> Option<Aim> {
        if kind.contains("Satellite") {
            Some(Aim::Satellite)
        } else if kind.contains("Laser") {
            Some(Aim::Laser)
        } else {
            None
        }
    }

    /// Its designator's template.
    pub fn designator(self) -> &'static str {
        match self {
            Aim::Satellite => "Satellite Designator",
            Aim::Laser => "Laser Designator",
        }
    }
}

/// The laser locks after it has been on this long (seconds).
///
/// From the 360 code (round 64, `docs/fidelity/support-strikes.md`;
/// `LaserDesignator_Update` 0x823911F0 under `Gun_Update` 0x8227F958):
/// the laser is on while fire is held with a valid aim; turning on sets
/// the timer to 0 and it adds the frame time while on. On the frame it
/// first reaches 1.0 (0x820BAEE8) the designator's callback (the one
/// `Airstrike.EquipDesignator` stored: the laser item's `LaserFinished`)
/// runs once with the target object. Moving the beam does not reset the
/// timer; only turning the laser off and on does. Each frame on, the
/// target object goes to the beam's end (`Gun_UpdateTargetMarker`
/// 0x82391090), before the lock and after it; turned off after the lock,
/// the designator is taken from her (`Designator_Remove`) and the target
/// let go.
pub const LASE_TIME: f32 = 1.0;

/// A support item she holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub count: u32,
    /// Costs her nothing (the support box's "FREE").
    pub free: bool,
}

/// Where a call stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    /// The support menu is open.
    Menu,
    /// The designator coming up: seconds until the view opens.
    Holding { left: f32 },
    /// Looking down through the satellite: the view's middle (x, z) and
    /// seconds since it opened.
    Viewing { at: Vec2, open: f32 },
    /// The timing wheel turns over the confirmed spot (`from`, where the
    /// view was as its needle started; the view may still move a little,
    /// to `at`): seconds since it came up, which
    /// wedges were pressed in, and the last press while its mark shows: in
    /// a wedge or not, seconds since.
    Timing {
        at: Vec2,
        from: Vec2,
        open: f32,
        turned: f32,
        hit: [bool; 2],
        mark: Option<(bool, f32)>,
    },
    /// Both wedges pressed in: the check shows, this many seconds more.
    Confirmed {
        at: Vec2,
        open: f32,
        turned: f32,
        left: f32,
    },
    /// Aiming a designator the scripts handed her ([`Aim`]): the
    /// satellite's view middle (x, z), seconds since it opened, and how
    /// long fire has been held on the laser's spot.
    Designating {
        aim: Aim,
        at: Vec2,
        open: f32,
        held: f32,
    },
}

/// What she does at the support this tick, from her keys.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Call {
    /// The support key (up): the support menu opens, or its line moves up.
    pub menu: bool,
    /// The support key down: the menu opens, or its line moves down.
    pub menu_down: bool,
    pub use_pressed: bool,
    /// Fire held.
    pub fire: bool,
    /// Her left stick or walk keys: right and up the screen, -1 to 1. It
    /// steers the view; a fresh push shuts an open menu ([`menu_shuts`]).
    pub steer: Vec2,
    /// Reload or melee freshly pressed (the pad's X and B): of no use to
    /// an open menu, which shuts on them.
    pub other: bool,
    /// A weapon taken up: the call is put away.
    pub select: bool,
    /// She was hurt: the satellite's view is called off (a tutorial line
    /// says so: taking damage cancels it), a laser is not ([`hit_cancels`]).
    pub hurt: bool,
    /// The PDA key: the PDA opens, or closes.
    pub pda: bool,
    /// Where the crosshair is on (for the laser).
    pub aim_at: Option<Vec3>,
    /// The support keys don't open the menu now ([`Gate::no_menu`]).
    pub no_menu: bool,
    /// An open menu is put away ([`Gate::shut`]).
    pub shut: bool,
}

/// What keeps her from the support menu, besides the script's input lock
/// and dialog boxes, which take all her keys.
///
/// From the 360 code: her on-foot handler (0x824333E0) posts the menu's
/// `Enter` on a fresh d-pad up or down, unless her action is one of a
/// jump's (`JumpTakeoffMoving`, `JumpTakeoffStationary`, `Jump`,
/// `JumpLandMoving`, `JumpLandStationary`, `Fall`), she carries someone
/// (human record flag 0x10; it then posts the menu's `Exit`) or she is
/// paired with whoever she subdues (flag 0x40). In cinematic mode its
/// layer (vtable 0x820ECB50, priority 0x12, mask 0x7FFFFE) lies over the
/// on-foot one (priority 0x0E) and leaves it no button.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gate {
    /// The scripts have her in cinematic mode: a cutscene, a briefing, a
    /// talk with Fiona.
    pub cinematic: bool,
    /// Inside an HQ, the PMC's or a faction's. From the scripts:
    /// `MrxHq.GlobalEnter` puts the HUD to sleep, the menu with it, until
    /// `GlobalExit`. The engine still sends the `Enter` there; asleep the
    /// menu is not drawn and never ends its opening, so it confirms
    /// nothing. Here it just doesn't open.
    pub hq: bool,
    pub leaping: bool,
    pub carrying: bool,
    pub subduing: bool,
}

impl Gate {
    /// Whether the support keys leave the menu shut.
    pub fn no_menu(self) -> bool {
        self.cinematic || self.hq || self.leaping || self.carrying || self.subduing
    }

    /// Whether an open menu is put away: only carrying someone does it
    /// (the 360's `Exit`). Nothing is posted as a scene starts, so what is
    /// open then stays ([`Support::keeps_keys`]).
    pub fn shut(self) -> bool {
        self.carrying
    }
}

/// What came down this step, where (x, z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Impact {
    Bomb(Vec2),
    /// The bomb's final strike, [`FINAL_AFTER`] seconds on.
    Final(Vec2),
}

impl Impact {
    pub fn at(self) -> Vec2 {
        match self {
            Impact::Bomb(at) | Impact::Final(at) => at,
        }
    }
}

/// What of `intent` an open support menu leaves her: looking about, the
/// aim, her throw and the weapon switch. The walk, the jump, the use key,
/// fire and the rest are the menu's.
///
/// From the 360 code: the menu's layer claims pad bits 1 to 12 and 20 (mask
/// 0x101FFE, 0x82374E98) and the on-foot layer under it gets only the rest
/// (0x824386F0). In 0x8285A0E8's order those are the d-pad, Y, A, X and B,
/// the left stick's halves and the right trigger. Left to her are the right
/// stick (13 to 16), the left trigger (17, the aim), the left bumper (18,
/// the throw), the right bumper (21, the weapon switch) and the sticks'
/// presses.
pub fn left_by_menu(intent: Intent) -> Intent {
    Intent {
        look: intent.look,
        look_stick: intent.look_stick,
        trigger: Trigger {
            aim: intent.trigger.aim,
            throw: intent.trigger.throw,
            throw_held: intent.trigger.throw_held,
            select: intent.trigger.select,
            ..Trigger::default()
        },
        ..Intent::default()
    }
}

/// What of `intent` the laser designator in her hands leaves her: her
/// walk, jump and look, and the aim. Fire is the laser's.
pub fn left_by_laser(intent: Intent) -> Intent {
    Intent {
        movement: intent.movement,
        sprint: intent.sprint,
        walk: intent.walk,
        jump: intent.jump,
        look: intent.look,
        look_stick: intent.look_stick,
        trigger: Trigger {
            aim: intent.trigger.aim,
            ..Trigger::default()
        },
        ..Intent::default()
    }
}

/// Which halves of the left stick's two ways are pressed (left, right,
/// down, up): past half way over.
///
/// From the 360 code: `PadInput_Update` (0x8225D188) sets a half's bit
/// while its byte is over 0x80 of 255, and its fresh-press word for the one
/// frame the bit comes on.
fn stick_halves(stick: Vec2) -> [bool; 4] {
    [stick.x < -0.5, stick.x > 0.5, stick.y < -0.5, stick.y > 0.5]
}

/// Whether the press shuts an open menu: one the menu's layer claims and
/// the menu has no use for. `was` and `now` are the stick's halves last
/// tick and this ([`stick_halves`]), `other` a fresh reload or melee.
///
/// From the 360 code: while the menu is open its layer (vtable 0x820ECAA0)
/// hands the scripts every fresh press in its mask, bits 1 to 12 and 20, by
/// its number (0x82444B50). From the scripts (the support menu module's
/// input handler): the d-pad's up and down move the line, its left and
/// right do nothing, A or the right trigger uses the item, and any other
/// press shuts the menu: X, Y, B and the left stick's halves. It has no
/// time limit of its own.
///
/// Not the same here: Y is the use key, which the port has as a second
/// confirm, so it uses the item.
fn menu_shuts(was: [bool; 4], now: [bool; 4], other: bool) -> bool {
    other || was.iter().zip(now).any(|(&was, now)| now && !was)
}

/// What the HUD shows of the timing wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelHud {
    /// The needle: radians clockwise from the top.
    pub angle: f32,
    /// The wedges: their middles (radians clockwise from the top), and
    /// whether pressed in; how far each reaches either side (radians).
    pub sectors: [(f32, bool); 2],
    pub wedge: f32,
    /// The last press's mark while it shows: a check (in a wedge) or a
    /// cross.
    pub mark: Option<bool>,
    /// 1 while it turns, growing from 0 as it opens and shrinking to 0 as
    /// it goes once both are pressed.
    pub size: f32,
}

/// A line of the support menu, as the HUD lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuLine {
    pub name: String,
    /// How it is called in (`"Smoke"`).
    pub method: String,
    /// How many she holds, where the scripts keep a count.
    pub count: Option<u32>,
    pub free: bool,
    /// Its price in cash and what a call takes in fuel.
    pub cash: u32,
    pub fuel: u32,
    /// The recruit it needs, while they are out.
    pub busy: Option<String>,
}

impl MenuLine {
    /// Its count, cost and how it is called in, as one line.
    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.count.map(|n| format!("x{n}")));
        if self.free {
            parts.push("FREE".to_owned());
        } else {
            parts.push(format!("${}", thousands(self.cash)));
        }
        if self.fuel > 0 {
            parts.push(format!("{} fuel", thousands(self.fuel)));
        }
        if !self.method.is_empty() {
            parts.push(self.method.clone());
        }
        parts.extend(self.busy.iter().map(|who| format!("{who} unavailable")));
        parts.join("   ·   ")
    }
}

/// `n` with a comma between its thousands.
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// What the HUD shows of the support.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SupportHud {
    /// The item ready to call: its name, how it is called in, how many,
    /// and whether free.
    pub item: Option<(String, String, u32, bool)>,
    /// The support menu is open.
    pub menu: bool,
    /// The Satellite Guided Bomb is all she holds (how many, whether
    /// free): the game's own support box shows it.
    pub satellite_only: Option<(u32, bool)>,
    /// The open menu's lines, and the one chosen, where the game's own box
    /// does not show them ([`satellite_only`](Self::satellite_only)).
    pub list: Vec<MenuLine>,
    pub selected: usize,
    /// She holds the designator: its name.
    pub designator: Option<String>,
    /// Fire is held on the laser designator's spot (the laser is on).
    pub lasing: bool,
    /// Looking through the satellite: the view's middle (on the ground
    /// she stands on), seconds since it opened (the "time of operation")
    /// and the cost ($K).
    pub satellite: Option<(Vec3, f32, f32)>,
    /// The timing wheel.
    pub wheel: Option<WheelHud>,
    /// The PDA is open.
    pub pda: bool,
}

/// Her support: the items she holds, the call under way, the bombs on
/// their way.
#[derive(Debug, Default)]
pub struct Support {
    pub items: Vec<Item>,
    pub phase: Phase,
    /// Bombs on their way, and final strikes to come: where, seconds left.
    inbound: Vec<(Vec2, f32)>,
    finals: Vec<(Vec2, f32)>,
    /// Fire was held last tick, or counts as held
    /// ([`controls_withheld`](Self::controls_withheld)): a press is fire
    /// going down.
    fire_was: bool,
    /// The camera's shake ([`m2_engine::camera_shake`]), and the bombs
    /// that landed since it last stepped (where, to start their shakes).
    pub shake: m2_engine::camera_shake::CameraShake,
    pub shake_at: Vec<Vec3>,
    /// What came down in the last step.
    pub landed: Vec<Impact>,
    /// The events for the scripts from the last step
    /// ([`TARGETTING_START`]..., [`PDA_OPEN`], [`PDA_CLOSE`]).
    pub posts: Vec<&'static str>,
    /// The interface sounds to play from the last step ([`CUE_POPUP`]...).
    pub cues: Vec<&'static str>,
    /// The PDA is open.
    pub pda: bool,
    /// A GPS beacon set (`[x, z]`) for the scripts' `"GPS Beacon Set"`,
    /// not yet posted: the autoplay's, since this stand-in PDA has no map
    /// to set one on (the game's HUD sends its map's own).
    pub beacon: Option<[f32; 2]>,
    /// Seconds a strike has been wanted with nothing to call it with
    /// ([`fallback`](Self::fallback)).
    wanted: f32,
    /// The scripts' items she holds, as they last said.
    pub stock: Vec<Stocked>,
    /// The menu's line chosen: her own items first, then [`stock`]'s.
    ///
    /// [`stock`]: Self::stock
    pub selected: usize,
    /// The left stick's halves pressed last tick ([`stick_halves`]), or
    /// counted so ([`controls_withheld`](Self::controls_withheld)).
    stick_was: [bool; 4],
    /// An item of [`stock`](Self::stock) she chose in the menu, for the
    /// scripts to call in.
    pub call_in: Option<String>,
    /// Where an aimed designator came down: its template and the spot
    /// (on the ground she stands on, for the satellite's). For the laser,
    /// the lock: the spot is the beam's end as it locks.
    pub designated: Option<(&'static str, Vec3)>,
    /// The laser is on this tick, its beam ending here: the target object
    /// goes there ([`LASE_TIME`]).
    pub beam: Option<Vec3>,
    /// The laser was turned off after its lock this tick: the target is
    /// let go.
    pub laser_released: bool,
    /// The satellite view and its wheel under way are for a designator the
    /// scripts handed her: its confirmed spot goes back to them
    /// ([`designated`](Self::designated)), and their item's own script
    /// brings the strike in, not the alpha's bomb.
    scripted: bool,
    /// Where she stood last tick.
    here: Vec3,
}

/// A line of the support menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry<'a> {
    Own(Item),
    Stocked(&'a Stocked),
}

impl Entry<'_> {
    /// As the menu lists it.
    fn line(&self) -> MenuLine {
        match self {
            Entry::Own(i) => MenuLine {
                name: i.kind.name().to_owned(),
                method: i.kind.method().to_owned(),
                count: Some(i.count),
                free: i.free,
                ..MenuLine::default()
            },
            Entry::Stocked(s) => MenuLine {
                name: s.name.clone(),
                method: s.method.clone(),
                count: (!s.uncounted).then_some(s.count),
                free: s.free,
                cash: s.cash,
                fuel: s.fuel,
                busy: s.busy.clone(),
            },
        }
    }
}

/// The wedge of the wheel the needle at `angle` (radians clockwise from
/// the top) is in, if any.
pub fn sector(angle: f32) -> Option<usize> {
    SECTORS
        .iter()
        .position(|&mid| ((angle - mid + PI).rem_euclid(TAU) - PI).abs() <= WEDGE)
}

/// The wedge a press with the needle at `angle` on lap `lap` counts in:
/// the needle is in it, or left it no more than [`LATE_PRESS`] ago.
fn pressed_in(lap: u32, angle: f32) -> Option<usize> {
    let late = TAU * LATE_PRESS / lap_time(lap);
    SECTORS
        .iter()
        .position(|&mid| (angle - (mid - WEDGE)).rem_euclid(TAU) <= 2.0 * WEDGE + late)
}

/// How long the needle's lap `lap` (from 0) takes, seconds.
fn lap_time(lap: u32) -> f32 {
    (FIRST_LAP * LAP_GROWTH.powi(lap.min(64) as i32)).min(LAST_LAP)
}

/// The needle `turned` seconds after the wheel came up: its lap (from 0)
/// and its angle (radians clockwise from the top, from 0 again each lap);
/// none while the wheel opens.
pub fn needle(turned: f32) -> Option<(u32, f32)> {
    let mut t = turned - WHEEL_OPEN;
    if t < 0.0 {
        return None;
    }
    let mut lap = 0;
    loop {
        let length = lap_time(lap);
        if length >= LAST_LAP {
            let laps = (t / length).floor();
            let into = (t - laps * length).max(0.0);
            return Some((lap + laps as u32, (into / length * TAU).rem_euclid(TAU)));
        }
        if t < length {
            return Some((lap, t / length * TAU));
        }
        t -= length;
        lap += 1;
    }
}

/// The satellite's view: straight down from high over `at` (x, z), the
/// ground about `ground` high, north (+z) up the screen.
pub fn satellite_view(at: Vec2, ground: f32, aspect: f32) -> View {
    let eye = Vec3::new(at.x, ground + SAT_HEIGHT, at.y);
    let fov = default_fov_y(aspect);
    View {
        view: Mat4::look_to_rh(eye, Vec3::NEG_Y, Vec3::Z),
        // Reversed depth, as `View::perspective`.
        projection: Mat4::perspective_rh(fov, aspect, SAT_FAR, SAT_NEAR),
        near: SAT_NEAR,
        far: SAT_FAR,
        lighting: Default::default(),
    }
}

impl Support {
    /// The first item she can call.
    pub fn ready(&self) -> Option<Item> {
        self.items.iter().copied().find(|i| i.count > 0)
    }

    /// The support menu's lines: her own items she holds, then the
    /// scripts'.
    pub fn entries(&self) -> Vec<Entry<'_>> {
        self.items
            .iter()
            .filter(|i| i.count > 0)
            .map(|&i| Entry::Own(i))
            .chain(
                self.stock
                    .iter()
                    .filter(|s| s.count > 0)
                    .map(Entry::Stocked),
            )
            .collect()
    }

    /// The scripts' items she holds now. The line chosen stays on its item
    /// as others come and go (OilCon002 gives and takes back a delivery as
    /// she enters and leaves a circle); its own item gone, on the line in
    /// its place.
    pub fn set_stock(&mut self, stock: Vec<Stocked>) {
        let chosen = match self.chosen() {
            Some(Entry::Stocked(s)) => Some(s.key.clone()),
            _ => None,
        };
        self.stock = stock;
        let entries = self.entries();
        let at = chosen.and_then(|key| {
            entries
                .iter()
                .position(|e| matches!(e, Entry::Stocked(s) if s.key == key))
        });
        self.selected = at.unwrap_or(self.selected.min(entries.len().saturating_sub(1)));
    }

    /// The menu's line chosen, if there are any.
    pub fn chosen(&self) -> Option<Entry<'_>> {
        let entries = self.entries();
        let n = entries.len();
        entries
            .into_iter()
            .nth(self.selected.min(n.saturating_sub(1)))
    }

    /// The scripts handed her a designator of kind `kind`: an aimed one
    /// is taken up here (the thrown ones are the fight's to throw).
    /// Whether it was.
    pub fn equip(&mut self, kind: &str) -> bool {
        let Some(aim) = Aim::of(kind) else {
            return false;
        };
        // The satellite's: the view and its timing wheel, as the
        // designator's script (`MrxSupportDesignatorSatellite`, its
        // interface `mrxguisatellite`) runs them for every satellite item;
        // the spot goes back to the scripts once both wedges are hit.
        if aim == Aim::Satellite {
            // Taken up already: the view opens on the next step.
            self.scripted = true;
            self.phase = Phase::Holding { left: 0.0 };
            return true;
        }
        self.phase = Phase::Designating {
            aim,
            at: Vec2::new(self.here.x, self.here.z),
            open: 0.0,
            held: 0.0,
        };
        true
    }

    /// The scripts took her designator back: an aimed one is put away.
    pub fn unequip(&mut self) {
        if matches!(self.phase, Phase::Designating { .. }) {
            self.phase = Phase::Idle;
        }
    }

    /// Aiming a designator with the laser: she looks and aims as she
    /// does with a gun, and fire is the laser's.
    pub fn lasing(&self) -> bool {
        matches!(
            self.phase,
            Phase::Designating {
                aim: Aim::Laser,
                ..
            }
        )
    }

    /// Gives her `quantity` free `kind` (the scripts' `AddFreebie`), to
    /// hold at most `limit` if given.
    pub fn grant(&mut self, kind: Kind, quantity: u32, limit: Option<u32>) {
        let most = limit.unwrap_or(u32::MAX);
        match self.items.iter_mut().find(|i| i.kind == kind) {
            Some(i) => {
                i.count = i.count.saturating_add(quantity).min(most);
                i.free = true;
            }
            None => self.items.push(Item {
                kind,
                count: quantity.min(most),
                free: true,
            }),
        }
    }

    /// Keeps her from being stuck without a strike the mission needs:
    /// while `wanted` (a target only a strike brings down is marked) and
    /// she has no `kind`, isn't calling one and none is on its way, the
    /// seconds add up; after [`FALLBACK_AFTER`] one is due her. Returns
    /// whether it is: the caller asks the scripts for their free one
    /// (Invented: the game has no such fallback).
    pub fn fallback(&mut self, kind: Kind, wanted: bool, dt: f32) -> bool {
        // Hers, or the scripts' free one in her stock.
        let has = self.items.iter().any(|i| i.kind == kind && i.count > 0)
            || self
                .stock
                .iter()
                .any(|s| s.count > 0 && Kind::from_freebie(&s.key) == Some(kind));
        if !wanted || has || self.busy() || !self.inbound.is_empty() {
            self.wanted = 0.0;
            return false;
        }
        self.wanted += dt;
        if self.wanted < FALLBACK_AFTER {
            return false;
        }
        self.wanted = 0.0;
        true
    }

    /// Whether the open menu or view keeps its keys in cinematic mode.
    /// From the 360 code: their layers (the GUI overlay's, priority 0x15,
    /// and the satellite's, 0x17 and 0x18) lie over the cinematic one
    /// (0x12). A designator in her hands is the on-foot layer's, below it.
    /// The on-foot layer (0x0E) lies below them too and gets only the
    /// buttons they leave (0x824386F0), and the menu claims the face
    /// buttons (mask 0x101FFE, 0x82374E98): so with one open the use key
    /// starts no hijack and takes no context action.
    pub fn keeps_keys(&self) -> bool {
        self.phase == Phase::Menu || self.looking().is_some()
    }

    /// She holds the designator, before the view opens.
    pub fn holding(&self) -> bool {
        matches!(self.phase, Phase::Holding { .. })
    }

    /// Where the satellite looks (x, z), while she looks through it.
    pub fn looking(&self) -> Option<Vec2> {
        match self.phase {
            Phase::Viewing { at, .. }
            | Phase::Timing { at, .. }
            | Phase::Confirmed { at, .. }
            | Phase::Designating {
                aim: Aim::Satellite,
                at,
                ..
            } => Some(at),
            _ => None,
        }
    }

    /// The call or the PDA has her keys (the menu open, the designator
    /// coming up, the satellite's view up, the PDA open): she doesn't
    /// move, shoot or use what is near.
    pub fn busy(&self) -> bool {
        self.phase != Phase::Idle || self.pda
    }

    /// Seconds until the soonest bomb lands.
    pub fn inbound(&self) -> Option<f32> {
        self.inbound.iter().map(|b| b.1).min_by(f32::total_cmp)
    }

    /// The wheel's needle is in a wedge not yet pressed in (the moment to
    /// press).
    pub fn wheel_ready(&self) -> bool {
        matches!(self.phase, Phase::Timing { turned, hit, .. }
            if needle(turned).and_then(|n| sector(n.1)).is_some_and(|i| !hit[i]))
    }

    /// Something else had her controls this tick: whatever she holds down
    /// as they come back counts as held since before, so only what she lets
    /// go and pushes again is a press.
    ///
    /// From the 360 code: a press is a bit up last frame and down this one
    /// in the pad's own words (`PadInput_Update` 0x8225D188), whichever
    /// layer has the pad. The port can't see all of the pad meanwhile (a
    /// dialog box reads it apart), so a press in the very tick the controls
    /// come back is missed (invented).
    pub fn controls_withheld(&mut self) {
        self.fire_was = true;
        self.stick_was = [true; 4];
    }

    /// One tick of `dt` seconds with her at `her`.
    pub fn step(&mut self, call: Call, her: Vec3, dt: f32) {
        self.beam = None;
        self.laser_released = false;
        self.landed.clear();
        self.posts.clear();
        self.cues.clear();
        let fired = call.fire && !self.fire_was;
        self.fire_was = call.fire;
        let press = fired || call.use_pressed;
        let here = Vec2::new(her.x, her.z);
        self.here = her;
        // The support keys, up and down: either opens the menu, then moves
        // its line; a weapon taken up puts it away (invented: the 360's
        // menu leaves the weapon switch to her and stays open).
        let support = call.menu || call.menu_down;
        let back = support || call.select;
        // The menu's line moves once for each press up or down.
        let pushed = match (call.menu, call.menu_down) {
            (true, false) => Some(1),
            (false, true) => Some(-1),
            _ => None,
        };
        // Of presses in one tick the menu's script reads the lowest number:
        // the d-pad's, then the buttons and the stick, then the trigger.
        let stick = stick_halves(call.steer);
        let shuts = !support && menu_shuts(self.stick_was, stick, call.other);
        self.stick_was = stick;
        let uses = call.use_pressed || (fired && !support && !shuts);
        // The PDA opens and shuts with its key while no call is under way;
        // while it is open the call's keys do nothing.
        if call.pda && self.phase == Phase::Idle {
            self.pda = !self.pda;
            self.posts.push(if self.pda { PDA_OPEN } else { PDA_CLOSE });
        }
        // Screen right is the world's -x, looking down with north (+z) up.
        let steer = |at: Vec2| {
            let speed = view_speed(her.y + SAT_HEIGHT);
            view_moved(
                at,
                Vec2::new(-call.steer.x, call.steer.y) * speed * dt,
                here,
            )
        };
        self.phase = match self.phase {
            Phase::Menu if call.shut => Phase::Idle,
            _ if self.pda => self.phase,
            Phase::Idle if support && !call.no_menu && !self.entries().is_empty() => Phase::Menu,
            Phase::Idle => Phase::Idle,
            Phase::Menu if call.select => Phase::Idle,
            Phase::Menu if uses => match self.chosen() {
                Some(Entry::Own(_)) => Phase::Holding { left: EQUIP_TIME },
                // The scripts call it in, and hand her its designator.
                Some(Entry::Stocked(s)) => {
                    self.call_in = Some(s.key.clone());
                    Phase::Idle
                }
                None => Phase::Idle,
            },
            // Its last item taken back shuts it (the scripts' `RemoveItem`
            // and `RemoveAll`).
            Phase::Menu if shuts || self.entries().is_empty() => Phase::Idle,
            Phase::Menu => {
                let n = self.entries().len().max(1);
                self.selected = match pushed {
                    // Up the list.
                    Some(1) => (self.selected.min(n - 1) + n - 1) % n,
                    Some(_) => (self.selected.min(n - 1) + 1) % n,
                    None => self.selected.min(n - 1),
                };
                Phase::Menu
            }
            Phase::Designating { aim, .. } if back || call.hurt && aim == Aim::Satellite => {
                Phase::Idle
            }
            Phase::Designating {
                aim: Aim::Satellite,
                at,
                ..
            } if press => {
                self.designated = Some((Aim::Satellite.designator(), Vec3::new(at.x, her.y, at.y)));
                Phase::Idle
            }
            Phase::Designating {
                aim: Aim::Satellite,
                at,
                open,
                held,
            } => Phase::Designating {
                aim: Aim::Satellite,
                at: steer(at),
                open: open + dt,
                held,
            },
            Phase::Designating {
                aim: Aim::Laser,
                at,
                open,
                held,
            } => match (call.fire, call.aim_at) {
                // On: the target object on the beam's end, the timer
                // running; the lock on the frame it first reaches its
                // time, after which the laser may stay on.
                (true, Some(p)) => {
                    self.beam = Some(p);
                    if held < LASE_TIME && held + dt >= LASE_TIME {
                        self.designated = Some((Aim::Laser.designator(), p));
                    }
                    Phase::Designating {
                        aim: Aim::Laser,
                        at: Vec2::new(p.x, p.z),
                        open: open + dt,
                        held: held + dt,
                    }
                }
                // Off after the lock: the designator is put away.
                _ if held >= LASE_TIME => {
                    self.laser_released = true;
                    Phase::Idle
                }
                // Off before it: the next press starts from 0.
                _ => Phase::Designating {
                    aim: Aim::Laser,
                    at,
                    open: open + dt,
                    held: 0.0,
                },
            },
            Phase::Holding { .. }
                if back || call.hurt || (self.ready().is_none() && !self.scripted) =>
            {
                Phase::Idle
            }
            Phase::Holding { left } if left <= dt => {
                self.posts.push(TARGETTING_START);
                Phase::Viewing {
                    at: here,
                    open: 0.0,
                }
            }
            Phase::Holding { left } => Phase::Holding { left: left - dt },
            Phase::Viewing { .. } | Phase::Timing { .. } if back || call.hurt => {
                self.posts.push(TARGETTING_CANCELLED);
                Phase::Idle
            }
            Phase::Viewing { at, open } if press => {
                self.cues.push(CUE_POPUP);
                Phase::Timing {
                    at,
                    from: at,
                    open: open + dt,
                    turned: 0.0,
                    hit: [false; 2],
                    mark: None,
                }
            }
            Phase::Viewing { at, open } => Phase::Viewing {
                at: steer(at),
                open: open + dt,
            },
            Phase::Timing {
                at,
                from,
                open,
                turned,
                mut hit,
                mark,
            } => {
                let open = open + dt;
                let at = steer(at);
                // The spot she mustn't move off is where the view is as the
                // needle starts, half a second after the press (round 96:
                // the satellite interface takes it then).
                let from = if needle(turned).is_none() { at } else { from };
                let mut mark = mark.map(|(h, t)| (h, t + dt)).filter(|m| m.1 < MARK_SHOWS);
                // A press counts once the needle goes: in a wedge not yet
                // pressed in, or out of them, which undoes those made.
                if press && let Some((lap, angle)) = needle(turned) {
                    match pressed_in(lap, angle).filter(|&i| !hit[i]) {
                        Some(i) => {
                            hit[i] = true;
                            mark = Some((true, 0.0));
                            self.posts.push(SECTOR_HIT);
                            self.cues.push(CUE_CORRECT);
                        }
                        None => {
                            hit = [false; 2];
                            mark = Some((false, 0.0));
                            self.posts.push(SECTOR_MISS);
                            self.cues.push(CUE_FAIL);
                        }
                    }
                }
                if needle(turned).is_none() && needle(turned + dt).is_some() {
                    self.posts.push(MINIGAME_START);
                }
                // A beep as the needle comes into a wedge.
                let wedge = |t: f32| needle(t).and_then(|n| sector(n.1));
                if let Some(i) = wedge(turned + dt)
                    && wedge(turned) != Some(i)
                {
                    self.cues.push(CUE_BEEP);
                }
                if at.distance(from) > WHEEL_MOVE {
                    // Moved off the spot: the wheel goes, the view stays.
                    Phase::Viewing { at, open }
                } else if hit.iter().all(|&h| h) {
                    if self.scripted {
                        // Their item, paid for when they called it in: the
                        // spot goes to their support manager.
                        self.designated = Some((
                            Aim::Satellite.designator(),
                            Vec3::new(from.x, her.y, from.y),
                        ));
                    } else {
                        if let Some(i) = self.items.iter_mut().find(|i| i.count > 0) {
                            i.count -= 1;
                        }
                        self.inbound.push((from, FALL_TIME));
                    }
                    Phase::Confirmed {
                        at: from,
                        open,
                        turned: turned + dt,
                        left: CHECK_SHOWS,
                    }
                } else {
                    Phase::Timing {
                        at,
                        from,
                        open,
                        turned: turned + dt,
                        hit,
                        mark,
                    }
                }
            }
            Phase::Confirmed { left, .. } if left <= dt => {
                self.posts.push(TARGETTING_SUCCESS);
                Phase::Idle
            }
            Phase::Confirmed {
                at,
                open,
                turned,
                left,
            } => Phase::Confirmed {
                at,
                open: open + dt,
                turned: turned + dt,
                left: left - dt,
            },
        };
        if matches!(self.phase, Phase::Idle | Phase::Menu) {
            self.scripted = false;
        }
        let mut landed = Vec::new();
        self.inbound.retain_mut(|(at, left)| {
            *left -= dt;
            if *left > 0.0 {
                return true;
            }
            landed.push(Impact::Bomb(*at));
            false
        });
        self.finals.retain_mut(|(at, left)| {
            *left -= dt;
            if *left > 0.0 {
                return true;
            }
            landed.push(Impact::Final(*at));
            false
        });
        for &impact in &landed {
            if let Impact::Bomb(at) = impact {
                self.finals.push((at, FINAL_AFTER));
                self.shake_at.push(Vec3::new(at.x, her.y, at.y));
            }
        }
        self.landed = landed;
    }

    /// The camera's shake one frame on, the camera at `eye` looking along
    /// `forward`: each bomb landed since starts its template's shake
    /// (0x823FA8A0, 0x824BE280), then the shake steps (0x824B8FA8). Its
    /// turn and shift now, at `scale` (the held item's
    /// `CameraShakeScale`; 1 when not read).
    pub fn shake_step(
        &mut self,
        dt: f32,
        eye: Vec3,
        forward: Vec3,
        scale: f32,
    ) -> m2_engine::camera_shake::ShakeView {
        let side = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        for at in std::mem::take(&mut self.shake_at) {
            self.shake.event(
                SHAKE_TYPE,
                SHAKE_AMPLITUDE,
                SHAKE_TIME,
                at.to_array(),
                None,
                eye.to_array(),
                side.to_array(),
                forward.to_array(),
            );
        }
        self.shake.step(dt, eye.to_array());
        self.shake.view(scale)
    }

    /// What the HUD shows, with her standing at height `ground`.
    pub fn hud(&self, ground: f32) -> SupportHud {
        let ready = self.ready();
        let on = |at: Vec2| Vec3::new(at.x, ground, at.y);
        // Free: it costs nothing.
        let cost = 0.0;
        // The needle stands at the top while the wheel opens.
        let wheel = |turned: f32, hit: [bool; 2], mark: Option<bool>, size: f32| {
            let (angle, opened) =
                needle(turned).map_or((0.0, (turned / WHEEL_OPEN).clamp(0.0, 1.0)), |n| (n.1, 1.0));
            WheelHud {
                angle,
                sectors: [(SECTORS[0], hit[0]), (SECTORS[1], hit[1])],
                wedge: WEDGE,
                mark,
                size: size * opened,
            }
        };
        let (satellite, wheel) = match self.phase {
            Phase::Viewing { at, open }
            | Phase::Designating {
                aim: Aim::Satellite,
                at,
                open,
                ..
            } => (Some((on(at), open, cost)), None),
            Phase::Timing {
                at,
                open,
                turned,
                hit,
                mark,
                ..
            } => (
                Some((on(at), open, cost)),
                Some(wheel(turned, hit, mark.map(|m| m.0), 1.0)),
            ),
            Phase::Confirmed {
                at,
                open,
                turned,
                left,
            } => (
                Some((on(at), open, cost)),
                Some(wheel(turned, [true; 2], Some(true), left / CHECK_SHOWS)),
            ),
            _ => (None, None),
        };
        // The menu's line chosen, or what she would call first.
        let item = match self.chosen() {
            Some(Entry::Stocked(s)) => Some((s.name.clone(), s.method.clone(), s.count, s.free)),
            Some(Entry::Own(i)) => Some((
                i.kind.name().to_owned(),
                i.kind.method().to_owned(),
                i.count,
                i.free,
            )),
            None => None,
        };
        let entries = self.entries();
        let satellite_only = match entries[..] {
            [Entry::Own(i)] => Some((i.count, i.free)),
            [Entry::Stocked(s)] if Kind::from_freebie(&s.key).is_some() => Some((s.count, s.free)),
            _ => None,
        };
        let menu = self.phase == Phase::Menu;
        let list: Vec<MenuLine> = if menu && satellite_only.is_none() {
            entries.iter().map(Entry::line).collect()
        } else {
            Vec::new()
        };
        let designator = match self.phase {
            Phase::Idle | Phase::Menu => None,
            Phase::Designating { aim, .. } => Some(aim.designator().to_owned()),
            _ => Some(
                ready
                    .map_or(Kind::SatelliteBomb, |i| i.kind)
                    .designator()
                    .to_owned(),
            ),
        };
        SupportHud {
            item,
            menu,
            satellite_only,
            selected: self.selected.min(list.len().saturating_sub(1)),
            list,
            designator,
            lasing: matches!(
                self.phase,
                Phase::Designating { aim: Aim::Laser, held, .. } if held > 0.0
            ),
            satellite,
            wheel,
            pda: self.pda,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a hit above half a point of health calls the view off.
    #[test]
    fn a_small_hit_leaves_the_view_up() {
        assert!(!hit_cancels(80.0, 80.0));
        assert!(!hit_cancels(80.0, 79.5));
        assert!(!hit_cancels(80.0, 79.6));
        assert!(hit_cancels(80.0, 79.4));
        // Healing never does.
        assert!(!hit_cancels(80.0, 95.0));
    }

    /// The 360's map camera law: 24 times a hundredth of its height a
    /// second, the height kept between 100 and 2000; a move past the
    /// radius is not made.
    #[test]
    fn the_view_moves_by_its_height_and_stops_at_its_reach() {
        assert!((view_speed(170.0) - 40.8).abs() < 1e-4);
        assert_eq!(view_speed(20.0), 24.0);
        assert_eq!(view_speed(5000.0), 480.0);
        let centre = Vec2::new(10.0, -5.0);
        let at = centre + Vec2::new(VIEW_REACH - 1.0, 0.0);
        assert_eq!(
            view_moved(at, Vec2::new(0.5, 0.0), centre),
            at + Vec2::new(0.5, 0.0)
        );
        assert_eq!(view_moved(at, Vec2::new(2.0, 0.0), centre), at);
        // Back inwards it moves as ever.
        assert_eq!(
            view_moved(at, Vec2::new(-2.0, 0.0), centre),
            at - Vec2::new(2.0, 0.0)
        );
    }

    const DT: f32 = 0.05;

    /// Steps `s` once, keeping what it posted.
    fn step(s: &mut Support, call: Call, her: Vec3, posts: &mut Vec<&'static str>) {
        s.step(call, her, DT);
        posts.extend(s.posts.iter().copied());
    }

    fn press_fire(s: &mut Support, her: Vec3, posts: &mut Vec<&'static str>) {
        let fire = Call {
            fire: true,
            ..Call::default()
        };
        step(s, fire, her, posts);
        step(s, Call::default(), her, posts);
    }

    /// Takes up the designator from the menu and waits for the view.
    fn open_view(s: &mut Support, her: Vec3, posts: &mut Vec<&'static str>) {
        for call in [
            Call {
                menu: true,
                ..Call::default()
            },
            Call {
                use_pressed: true,
                ..Call::default()
            },
        ] {
            step(s, call, her, posts);
        }
        assert!(s.holding());
        assert_eq!(
            s.hud(0.0).designator.as_deref(),
            Some("Satellite Designator")
        );
        while s.holding() {
            step(s, Call::default(), her, posts);
        }
    }

    /// Waits until the needle is (`into`) or isn't in a wedge not yet
    /// pressed in.
    fn wait_for(s: &mut Support, her: Vec3, into: bool, posts: &mut Vec<&'static str>) {
        for _ in 0..400 {
            if s.wheel_ready() == into {
                return;
            }
            step(s, Call::default(), her, posts);
        }
        panic!("the needle never came round: {:?}", s.phase);
    }

    /// The support keys don't open the menu in a scene, in an HQ, in a
    /// jump, or with someone carried or being subdued; else they do.
    #[test]
    fn the_menu_stays_shut_where_the_game_keeps_it_shut() {
        let free = Gate::default();
        let gates = [
            Gate {
                cinematic: true,
                ..free
            },
            Gate { hq: true, ..free },
            Gate {
                leaping: true,
                ..free
            },
            Gate {
                carrying: true,
                ..free
            },
            Gate {
                subduing: true,
                ..free
            },
        ];
        let press = |gate: Gate, down: bool| {
            let mut s = Support::default();
            s.grant(Kind::SatelliteBomb, 1, None);
            let call = Call {
                menu: !down,
                menu_down: down,
                no_menu: gate.no_menu(),
                shut: gate.shut(),
                ..Call::default()
            };
            s.step(call, Vec3::ZERO, DT);
            s.phase
        };
        for down in [false, true] {
            assert_eq!(press(free, down), Phase::Menu);
            for gate in gates {
                assert_eq!(press(gate, down), Phase::Idle, "{gate:?}");
            }
        }
    }

    /// Carrying someone puts an open menu away; nothing else does, and no
    /// gate touches an open view.
    #[test]
    fn only_carrying_puts_an_open_menu_away() {
        let free = Gate::default();
        let carrying = Gate {
            carrying: true,
            ..free
        };
        let scene = Gate {
            cinematic: true,
            hq: true,
            leaping: true,
            subduing: true,
            ..free
        };
        let held = |gate: Gate, phase: Phase| {
            let mut s = Support {
                phase,
                ..Support::default()
            };
            s.grant(Kind::SatelliteBomb, 1, None);
            let call = Call {
                no_menu: gate.no_menu(),
                shut: gate.shut(),
                ..Call::default()
            };
            s.step(call, Vec3::ZERO, DT);
            s.phase
        };
        assert_eq!(held(carrying, Phase::Menu), Phase::Idle);
        assert_eq!(held(scene, Phase::Menu), Phase::Menu);
        let view = Phase::Viewing {
            at: Vec2::ZERO,
            open: 0.0,
        };
        for gate in [carrying, scene] {
            assert!(matches!(held(gate, view), Phase::Viewing { .. }));
        }
    }

    /// The wheel up as a scene starts stays up with its keys, and she can
    /// back out of it; once out, the menu doesn't open.
    #[test]
    fn a_scene_leaves_the_wheel_to_her() {
        let her = Vec3::ZERO;
        let mut s = Support::default();
        assert!(!s.keeps_keys());
        s.grant(Kind::SatelliteBomb, 1, None);
        let mut posts = Vec::new();
        open_view(&mut s, her, &mut posts);
        press_fire(&mut s, her, &mut posts);
        let scene = Gate {
            cinematic: true,
            ..Gate::default()
        };
        let call = |menu: bool| Call {
            menu,
            no_menu: scene.no_menu(),
            shut: scene.shut(),
            ..Call::default()
        };
        step(&mut s, call(false), her, &mut posts);
        assert!(matches!(s.phase, Phase::Timing { .. }) && s.keeps_keys());
        step(&mut s, call(true), her, &mut posts);
        assert_eq!(s.phase, Phase::Idle);
        assert_eq!(posts.last(), Some(&TARGETTING_CANCELLED));
        step(&mut s, call(true), her, &mut posts);
        assert!(s.phase == Phase::Idle && !s.keeps_keys());
    }

    #[test]
    fn a_called_bomb_lands_where_the_view_was_confirmed() {
        let her = Vec3::new(-1470.0, -18.0, 2760.0);
        let gate = Vec2::new(-1472.0, 2825.0);
        let mut s = Support::default();
        let mut posts = Vec::new();
        // Nothing to call yet: the support key does nothing.
        let menu = Call {
            menu: true,
            ..Call::default()
        };
        step(&mut s, menu, her, &mut posts);
        assert_eq!(s.phase, Phase::Idle);
        // The scripts give one, then one more to hold at most one.
        s.grant(Kind::SatelliteBomb, 1, Some(1));
        s.grant(Kind::SatelliteBomb, 1, Some(1));
        assert_eq!(s.ready().map(|i| (i.count, i.free)), Some((1, true)));
        open_view(&mut s, her, &mut posts);
        assert_eq!(posts, [TARGETTING_START]);
        assert!(s.busy());
        assert_eq!(s.looking(), Some(Vec2::new(her.x, her.z)));
        // Steered over the gate, up the screen (north), at the speed its
        // height gives.
        let mut seconds = 0.0;
        for _ in 0..1000 {
            let at = s.looking().unwrap();
            let to = gate - at;
            if to.length() < 0.5 {
                break;
            }
            // Screen right is -x.
            let steer = Vec2::new(-to.x, to.y).clamp_length_max(1.0);
            let call = Call {
                steer,
                ..Call::default()
            };
            step(&mut s, call, her, &mut posts);
            seconds += DT;
        }
        assert!(s.looking().unwrap().distance(gate) < 1.0);
        // 65 m at 36.5 m/s (the camera 152 m up: she stands 18 m under
        // the sea's level), slowing over the last half metre.
        assert!((1.7..2.1).contains(&seconds), "{seconds}");
        press_fire(&mut s, her, &mut posts);
        assert!(matches!(s.phase, Phase::Timing { .. }));
        // The wheel opens with its needle at the top: presses don't count
        // yet, and it starts half a second on.
        assert_eq!(s.hud(0.0).wheel.map(|w| w.angle), Some(0.0));
        assert!(s.hud(0.0).wheel.unwrap().size < 1.0);
        press_fire(&mut s, her, &mut posts);
        assert_eq!(posts.last(), Some(&TARGETTING_START));
        wait_for(&mut s, her, true, &mut posts);
        assert_eq!(posts.last(), Some(&MINIGAME_START));
        // A press out of the wedges misses; one in each sends the bomb.
        wait_for(&mut s, her, false, &mut posts);
        // Well past the wedge, beyond a late press.
        for _ in 0..4 {
            step(&mut s, Call::default(), her, &mut posts);
        }
        press_fire(&mut s, her, &mut posts);
        assert_eq!(posts.last(), Some(&SECTOR_MISS));
        assert!(matches!(
            s.phase,
            Phase::Timing {
                hit: [false, false],
                ..
            }
        ));
        assert_eq!(s.hud(0.0).wheel.map(|w| w.mark), Some(Some(false)));
        // In a wedge: a hit; the same wedge again misses, undoing it.
        wait_for(&mut s, her, true, &mut posts);
        let press = Call {
            use_pressed: true,
            ..Call::default()
        };
        step(&mut s, press, her, &mut posts);
        assert_eq!(posts.last(), Some(&SECTOR_HIT));
        assert_eq!(s.hud(0.0).wheel.map(|w| w.mark), Some(Some(true)));
        assert!(!s.wheel_ready());
        step(&mut s, press, her, &mut posts);
        assert_eq!(posts.last(), Some(&SECTOR_MISS));
        assert!(matches!(
            s.phase,
            Phase::Timing {
                hit: [false, false],
                ..
            }
        ));
        for _ in 0..2 {
            wait_for(&mut s, her, false, &mut posts);
            wait_for(&mut s, her, true, &mut posts);
            step(&mut s, press, her, &mut posts);
            assert_eq!(posts.last(), Some(&SECTOR_HIT));
        }
        assert!(matches!(s.phase, Phase::Confirmed { .. }));
        assert_eq!(s.ready(), None);
        assert!(s.inbound().is_some());
        let mut landed = Vec::new();
        let mut back = None;
        for tick in 0..400 {
            step(&mut s, Call::default(), her, &mut posts);
            if back.is_none() && s.phase == Phase::Idle {
                back = Some(tick);
                assert_eq!(posts.last(), Some(&TARGETTING_SUCCESS));
            }
            landed.extend(s.landed.iter().map(|&l| (tick, l)));
        }
        assert_eq!(landed.len(), 2, "{landed:?}");
        assert!(matches!(landed[0].1, Impact::Bomb(at) if at.distance(gate) < 1.0));
        assert!(matches!(landed[1].1, Impact::Final(_)));
        // The view back to her at once, the bomb 7 s later, the final
        // strike 2 s after.
        let back = back.unwrap();
        assert!(back <= 4, "{back}");
        assert!((138..=145).contains(&(landed[0].0 - back)), "{landed:?}");
        assert!(
            (40..=41).contains(&(landed[1].0 - landed[0].0)),
            "{landed:?}"
        );
        // Spent: none given while none is wanted.
        assert!(!s.fallback(Kind::SatelliteBomb, false, 100.0));
        assert_eq!(s.ready(), None);
    }

    #[test]
    fn the_wheel_sounds_as_the_game_s_does() {
        let her = Vec3::ZERO;
        let mut s = Support::default();
        let mut posts = Vec::new();
        s.grant(Kind::SatelliteBomb, 1, Some(1));
        open_view(&mut s, her, &mut posts);
        let fire = Call {
            fire: true,
            ..Call::default()
        };
        step(&mut s, fire, her, &mut posts);
        assert_eq!(s.cues, [CUE_POPUP]);
        // A beep as the needle comes into a wedge.
        let mut beeped = false;
        for _ in 0..400 {
            if s.wheel_ready() {
                break;
            }
            step(&mut s, Call::default(), her, &mut posts);
            beeped |= s.cues.contains(&CUE_BEEP);
        }
        assert!(s.wheel_ready() && beeped);
        let press = Call {
            use_pressed: true,
            ..Call::default()
        };
        step(&mut s, press, her, &mut posts);
        assert_eq!(s.cues, [CUE_CORRECT]);
        step(&mut s, press, her, &mut posts);
        assert_eq!(s.cues, [CUE_FAIL]);
    }

    #[test]
    fn the_view_stays_within_reach_and_backs_out() {
        let her = Vec3::ZERO;
        let mut s = Support::default();
        let mut posts = Vec::new();
        s.grant(Kind::SatelliteBomb, 1, None);
        open_view(&mut s, her, &mut posts);
        let right = Call {
            steer: Vec2::new(1.0, 0.0),
            ..Call::default()
        };
        for _ in 0..1000 {
            step(&mut s, right, her, &mut posts);
        }
        let at = s.looking().unwrap();
        // It stops at the last step that stays inside the reach.
        let step_length = view_speed(SAT_HEIGHT) * DT;
        assert!(
            at.length() <= VIEW_REACH && at.length() > VIEW_REACH - step_length,
            "{at}"
        );
        // Right on the screen is -x.
        assert!(at.x < 0.0);
        let select = Call {
            select: true,
            ..Call::default()
        };
        step(&mut s, select, her, &mut posts);
        assert_eq!(s.phase, Phase::Idle);
        assert_eq!(posts, [TARGETTING_START, TARGETTING_CANCELLED]);
        assert_eq!(s.ready().map(|i| i.count), Some(1));
        // Hurt in the view, the call is off.
        open_view(&mut s, her, &mut posts);
        press_fire(&mut s, her, &mut posts);
        assert!(matches!(s.phase, Phase::Timing { .. }));
        let hurt = Call {
            hurt: true,
            ..Call::default()
        };
        step(&mut s, hurt, her, &mut posts);
        assert_eq!(s.phase, Phase::Idle);
        assert_eq!(posts.last(), Some(&TARGETTING_CANCELLED));
        assert_eq!(s.ready().map(|i| i.count), Some(1));
        // Moving the view off the spot puts the wheel away.
        open_view(&mut s, her, &mut posts);
        press_fire(&mut s, her, &mut posts);
        for _ in 0..40 {
            step(&mut s, right, her, &mut posts);
        }
        assert!(matches!(s.phase, Phase::Viewing { .. }), "{:?}", s.phase);
        step(&mut s, select, her, &mut posts);
    }

    #[test]
    fn the_wheel_opens_then_its_needle_slows_lap_by_lap() {
        assert_eq!(needle(0.4), None);
        assert_eq!(needle(0.5), Some((0, 0.0)));
        let (lap, a) = needle(0.75).unwrap();
        assert!(lap == 0 && (a - PI / 2.0).abs() < 1e-4);
        // The second lap takes 1.2 s, from the top again.
        let (lap, a) = needle(1.5 + 0.6).unwrap();
        assert!(lap == 1 && (a - PI).abs() < 1e-3, "{a}");
        // At most 7 s a lap.
        let mut t = WHEEL_OPEN;
        for lap in 0..20 {
            t += lap_time(lap);
        }
        let (lap, a) = needle(t + 3.5).unwrap();
        assert!(lap == 20 && (a - PI).abs() < 1e-3, "{lap} {a}");
        // The wedges: a quarter turn about the bottom and the top; a press
        // counts up to a tenth of a second (36 degrees on the first lap)
        // past one's far edge.
        assert_eq!(sector(0.0), Some(1));
        assert_eq!(sector(TAU - 0.1), Some(1));
        assert_eq!(sector(PI + 0.7), Some(0));
        assert_eq!(sector(PI / 2.0), None);
        let edge = PI / 4.0;
        assert_eq!(pressed_in(0, edge + 30f32.to_radians()), Some(1));
        assert_eq!(pressed_in(0, edge + 40f32.to_radians()), None);
        assert_eq!(pressed_in(0, -edge - 0.05), None);
        let in_wedges = (0..1000)
            .filter(|&k| sector(k as f32 / 1000.0 * TAU).is_some())
            .count();
        assert!((495..=505).contains(&in_wedges), "{in_wedges}");
    }

    #[test]
    fn the_pda_opens_and_closes_with_no_call_under_way() {
        let her = Vec3::ZERO;
        let mut s = Support::default();
        let mut posts = Vec::new();
        s.grant(Kind::SatelliteBomb, 1, Some(1));
        let pda = Call {
            pda: true,
            ..Call::default()
        };
        step(&mut s, pda, her, &mut posts);
        assert!(s.pda && s.busy() && s.hud(0.0).pda);
        // The support key does nothing meanwhile.
        let menu = Call {
            menu: true,
            ..Call::default()
        };
        step(&mut s, menu, her, &mut posts);
        assert_eq!(s.phase, Phase::Idle);
        step(&mut s, pda, her, &mut posts);
        assert!(!s.pda && !s.busy());
        assert_eq!(posts, [PDA_OPEN, PDA_CLOSE]);
        // Nor does the PDA's key at the menu.
        step(&mut s, menu, her, &mut posts);
        step(&mut s, pda, her, &mut posts);
        assert!(!s.pda && s.phase == Phase::Menu);
    }

    #[test]
    fn a_bomb_is_given_should_the_scripts_never_give_one() {
        let mut s = Support::default();
        assert_eq!(
            Kind::from_freebie("VzaCon01_SatBomb"),
            Some(Kind::SatelliteBomb)
        );
        assert_eq!(Kind::from_freebie("Flare"), None);
        // Wanted for a while, then not: the count starts again.
        assert!(!s.fallback(Kind::SatelliteBomb, true, FALLBACK_AFTER - 1.0));
        assert!(!s.fallback(Kind::SatelliteBomb, false, 0.1));
        assert!(!s.fallback(Kind::SatelliteBomb, true, FALLBACK_AFTER - 1.0));
        assert!(s.fallback(Kind::SatelliteBomb, true, 1.5));
        // The scripts' own free one, once in her stock: no more.
        assert_eq!(s.ready(), None, "the caller asks the scripts");
        s.stock.push(Stocked {
            key: "VzaCon01_SatBomb".into(),
            name: "Satellite Guided Bomb".into(),
            method: "Satellite".into(),
            count: 1,
            free: true,
            ..Stocked::default()
        });
        assert!(!s.fallback(Kind::SatelliteBomb, true, FALLBACK_AFTER * 2.0));
    }

    /// A satellite designator the scripts hand her opens the view and its
    /// wheel as her own does; both wedges hit, the spot goes back to the
    /// scripts (no bomb of the alpha's), where the view was as the needle
    /// started.
    #[test]
    fn the_scripts_satellite_runs_the_wheel_and_hands_the_spot_back() {
        let her = Vec3::new(100.0, 8.0, -50.0);
        let mut posts = Vec::new();
        let mut s = Support::default();
        s.step(Call::default(), her, DT);
        assert!(s.equip("Satellite Designator"));
        step(&mut s, Call::default(), her, &mut posts);
        assert_eq!(posts, [TARGETTING_START]);
        assert!(matches!(s.phase, Phase::Viewing { .. }), "{:?}", s.phase);
        press_fire(&mut s, her, &mut posts);
        assert!(matches!(s.phase, Phase::Timing { .. }));
        let press = Call {
            use_pressed: true,
            ..Call::default()
        };
        for _ in 0..2 {
            wait_for(&mut s, her, false, &mut posts);
            wait_for(&mut s, her, true, &mut posts);
            step(&mut s, press, her, &mut posts);
            assert_eq!(posts.last(), Some(&SECTOR_HIT));
        }
        assert!(matches!(s.phase, Phase::Confirmed { .. }));
        assert_eq!(
            s.designated,
            Some(("Satellite Designator", Vec3::new(her.x, her.y, her.z)))
        );
        assert_eq!(s.inbound(), None, "their script brings the bomb");
        // The check shows, then she is done; the next call is her own.
        for _ in 0..200 {
            step(&mut s, Call::default(), her, &mut posts);
        }
        assert_eq!(s.phase, Phase::Idle);
        assert!(posts.contains(&TARGETTING_SUCCESS));
        assert!(!s.scripted);
    }

    #[test]
    fn the_satellite_looks_down_with_north_up() {
        let v = satellite_view(Vec2::new(100.0, 200.0), 10.0, 16.0 / 9.0);
        let clip = |p: Vec3| {
            let c = v.projection * v.view * p.extend(1.0);
            c.truncate() / c.w
        };
        let middle = clip(Vec3::new(100.0, 10.0, 200.0));
        assert!(middle.x.abs() < 1e-4 && middle.y.abs() < 1e-4);
        assert!(clip(Vec3::new(100.0, 10.0, 230.0)).y > 0.1);
        assert!(clip(Vec3::new(70.0, 10.0, 200.0)).x > 0.1);
        // At 16:9 the default camera shows 45.4 degrees up and down: 142 m
        // of ground from the top of the screen to the bottom, 170 m up.
        assert!((default_fov_y(16.0 / 9.0).to_degrees() - 45.43).abs() < 0.02);
        assert!((clip(Vec3::new(100.0, 10.0, 271.18)).y - 1.0).abs() < 2e-3);
        // At 4:3 the 55 degrees are its width, 42.65 its height.
        let x = (default_fov_y(4.0 / 3.0) / 2.0).tan() * 4.0 / 3.0;
        assert!((2.0 * x.atan() - DEFAULT_FOV).abs() < 1e-5);
        assert!((default_fov_y(4.0 / 3.0).to_degrees() - 42.65).abs() < 0.02);
        // In front of the camera, within depth.
        assert!((0.0..=1.0).contains(&middle.z));
    }

    fn stocked(key: &str, method: &str) -> Stocked {
        Stocked {
            key: key.into(),
            name: key.into(),
            method: method.into(),
            count: 1,
            free: false,
            ..Stocked::default()
        }
    }

    /// Every item she holds is listed with its name, count and cost, and
    /// the line chosen keeps to its item as others are given and taken
    /// back: what is picked is what is shown.
    #[test]
    fn the_open_menu_lists_every_item_as_they_are_given_and_taken_back() {
        let her = Vec3::ZERO;
        let mut posts = Vec::new();
        let mut s = Support::default();
        let bomb = Stocked {
            count: 2,
            cash: 75_000,
            fuel: 220,
            ..stocked("OC_ClusterBomb", "Smoke")
        };
        let post = Stocked {
            free: true,
            uncounted: true,
            busy: Some("Copter".into()),
            ..stocked("OilCon002_Delivery", "Smoke")
        };
        let crates = Stocked {
            free: true,
            ..stocked("OilCon002_OC", "Smoke")
        };
        s.set_stock(vec![bomb.clone(), crates.clone()]);
        assert!(s.hud(0.0).list.is_empty(), "the menu is shut");
        let menu = Call {
            menu: true,
            ..Call::default()
        };
        let down = Call {
            menu_down: true,
            ..Call::default()
        };
        let pick = Call {
            use_pressed: true,
            ..Call::default()
        };
        step(&mut s, menu, her, &mut posts);
        step(&mut s, down, her, &mut posts);
        let shown = |s: &Support| {
            let hud = s.hud(0.0);
            assert_eq!(hud.satellite_only, None);
            let lines: Vec<String> = hud
                .list
                .iter()
                .map(|l| format!("{} {}", l.name, l.details()))
                .collect();
            (lines, hud.selected)
        };
        let bomb_line = "OC_ClusterBomb x2   ·   $75,000   ·   220 fuel   ·   Smoke".to_owned();
        let crates_line = "OilCon002_OC x1   ·   FREE   ·   Smoke".to_owned();
        assert_eq!(shown(&s), (vec![bomb_line.clone(), crates_line.clone()], 1));
        // Given one that sorts before the one chosen: still on hers.
        s.set_stock(vec![bomb.clone(), post, crates.clone()]);
        assert_eq!(
            shown(&s),
            (
                vec![
                    bomb_line,
                    "OilCon002_Delivery FREE   ·   Smoke   ·   Copter unavailable".into(),
                    crates_line.clone()
                ],
                2
            )
        );
        // Taken back, and another with it.
        s.set_stock(vec![crates.clone()]);
        assert_eq!(shown(&s), (vec![crates_line], 0));
        step(&mut s, pick, her, &mut posts);
        assert_eq!(s.call_in.take().as_deref(), Some("OilCon002_OC"));
        // The chosen one taken back: the line in its place.
        s.set_stock(vec![bomb.clone(), crates]);
        s.selected = 1;
        s.set_stock(vec![bomb]);
        assert_eq!(s.selected, 0);
        s.set_stock(Vec::new());
        assert_eq!(s.chosen(), None);
    }

    /// The last item taken back shuts an open menu, as the scripts' own does
    /// when it is left with none; one of several leaves it open.
    #[test]
    fn a_menu_left_with_no_items_shuts() {
        let mut s = Support {
            phase: Phase::Menu,
            ..Support::default()
        };
        s.set_stock(vec![stocked("a", "Smoke"), stocked("b", "Smoke")]);
        s.set_stock(vec![stocked("b", "Smoke")]);
        s.step(Call::default(), Vec3::ZERO, DT);
        assert_eq!(s.phase, Phase::Menu);
        s.set_stock(Vec::new());
        s.step(Call::default(), Vec3::ZERO, DT);
        assert_eq!(s.phase, Phase::Idle);
    }

    /// The Satellite Guided Bomb alone is the game's own box's to show,
    /// whatever its name in the player's language; with anything else, the
    /// list has it too.
    #[test]
    fn the_satellite_bomb_alone_is_left_to_the_games_own_box() {
        let mut s = Support::default();
        let bomb = Stocked {
            name: "Bombe".into(),
            free: true,
            ..stocked("VzaCon01_SatBomb", "Satellite")
        };
        s.phase = Phase::Menu;
        s.set_stock(vec![bomb.clone()]);
        let hud = s.hud(0.0);
        assert_eq!(hud.satellite_only, Some((1, true)));
        assert!(hud.list.is_empty());
        s.set_stock(vec![stocked("OC_ClusterBomb", "Smoke"), bomb]);
        let hud = s.hud(0.0);
        assert_eq!(hud.satellite_only, None);
        assert_eq!(hud.list.len(), 2);
    }

    #[test]
    fn a_refused_call_names_the_item_and_who_is_out() {
        assert_eq!(
            refusal("Listening Post", Some("Copter")),
            "[red][PDA.Support.denied.denied] Listening Post: Copter unavailable"
        );
        assert_eq!(
            refusal("Listening Post", None),
            "[red][PDA.Support.denied.denied] Listening Post"
        );
    }

    #[test]
    fn the_menu_lists_her_own_items_then_the_scripts_and_calls_one_in() {
        let her = Vec3::new(10.0, 2.0, 20.0);
        let mut posts = Vec::new();
        let mut s = Support::default();
        s.grant(Kind::SatelliteBomb, 1, None);
        s.stock = vec![stocked("Support", "Smoke"), stocked("clusterbomb", "Smoke")];
        assert_eq!(s.entries().len(), 3);
        let menu = Call {
            menu: true,
            ..Call::default()
        };
        step(&mut s, menu, her, &mut posts);
        assert_eq!(s.phase, Phase::Menu);
        // The support keys move the line (down, then back up), and stay
        // in the menu.
        let menu_down = Call {
            menu_down: true,
            ..Call::default()
        };
        step(&mut s, menu_down, her, &mut posts);
        assert_eq!(s.hud(0.0).item.map(|i| i.0).as_deref(), Some("Support"));
        step(&mut s, menu, her, &mut posts);
        assert_eq!(s.phase, Phase::Menu);
        // Down twice: the cluster bomb.
        for _ in 0..2 {
            step(&mut s, menu_down, her, &mut posts);
        }
        assert_eq!(s.hud(0.0).item.map(|i| i.0).as_deref(), Some("clusterbomb"));
        let pick = Call {
            use_pressed: true,
            ..Call::default()
        };
        step(&mut s, pick, her, &mut posts);
        assert_eq!(s.call_in.take().as_deref(), Some("clusterbomb"));
        assert_eq!(s.phase, Phase::Idle);
        // Up from the top goes round to the bottom.
        step(&mut s, menu, her, &mut posts);
        step(&mut s, menu, her, &mut posts);
        assert_eq!(s.selected, 1);
    }

    #[test]
    fn a_laser_held_on_its_spot_long_enough_marks_it() {
        let her = Vec3::new(0.0, 5.0, 0.0);
        let spot = Vec3::new(30.0, 2.0, 40.0);
        let mut posts = Vec::new();
        let mut s = Support::default();
        assert!(!s.equip("Smoke Designator"), "thrown, not aimed");
        assert!(s.equip("Laser Designator"));
        assert!(s.lasing() && s.busy());
        assert!(
            !s.hud(0.0).lasing,
            "the laser is off until fire is held on a spot"
        );
        let lase = Call {
            fire: true,
            aim_at: Some(spot),
            ..Call::default()
        };
        // Let go half way: it starts again.
        for _ in 0..10 {
            step(&mut s, lase, her, &mut posts);
        }
        step(&mut s, Call::default(), her, &mut posts);
        let mut ticks = 0;
        while s.designated.is_none() && ticks < 100 {
            step(&mut s, lase, her, &mut posts);
            ticks += 1;
        }
        // About its time (the seconds add up in steps of DT).
        assert!(
            (ticks - (LASE_TIME / DT).round() as i32).abs() <= 1,
            "{ticks}"
        );
        assert_eq!(s.designated, Some(("Laser Designator", spot)));
        assert_eq!(s.beam, Some(spot));
        // After the lock the laser stays on, its beam moving on (the
        // target object goes with it); the lock is not made again.
        s.designated = None;
        let moved = spot + Vec3::new(5.0, 0.0, -3.0);
        for _ in 0..30 {
            step(
                &mut s,
                Call {
                    aim_at: Some(moved),
                    ..lase
                },
                her,
                &mut posts,
            );
        }
        assert_eq!(s.beam, Some(moved));
        assert_eq!(s.designated, None);
        assert!(s.lasing());
        // Let go after it: the target is let go and the designator put
        // away.
        step(&mut s, Call::default(), her, &mut posts);
        assert!(s.laser_released && s.beam.is_none());
        assert_eq!(s.phase, Phase::Idle);
    }

    // 0x823911F0: moving the beam doesn't reset the timer; the lock comes
    // on the 60th tick at 60 Hz.
    #[test]
    fn the_laser_locks_after_one_second_on_however_the_beam_moves() {
        let her = Vec3::ZERO;
        let mut s = Support::default();
        assert!(s.equip("Laser Designator"));
        let mut ticks = 0;
        while s.designated.is_none() && ticks < 200 {
            let x = ticks as f32 * 0.7;
            let lase = Call {
                fire: true,
                aim_at: Some(Vec3::new(x, 0.0, 30.0 - x)),
                ..Call::default()
            };
            s.step(lase, her, 1.0 / 60.0);
            ticks += 1;
        }
        assert!((59..=61).contains(&ticks), "{ticks}");
        let x = (ticks - 1) as f32 * 0.7;
        assert_eq!(
            s.designated,
            Some(("Laser Designator", Vec3::new(x, 0.0, 30.0 - x)))
        );
    }

    /// The 360's laser looks at no damage (0x823911F0); the satellite's
    /// view is called off by a hit (0x82441DD8).
    #[test]
    fn a_hit_puts_away_the_satellites_view_and_not_the_laser() {
        let lase = Call {
            fire: true,
            aim_at: Some(Vec3::new(0.0, 0.0, 30.0)),
            hurt: true,
            ..Call::default()
        };
        let mut s = Support::default();
        assert!(s.equip("Laser Designator"));
        for _ in 0..62 {
            s.step(lase, Vec3::ZERO, 1.0 / 60.0);
        }
        assert!(s.designated.is_some(), "locked under fire");
        let mut s = Support::default();
        assert!(s.equip("Satellite Designator"));
        s.phase = Phase::Designating {
            aim: Aim::Satellite,
            at: Vec2::ZERO,
            open: 0.0,
            held: 0.0,
        };
        let hurt = Call {
            hurt: true,
            ..Call::default()
        };
        s.step(hurt, Vec3::ZERO, 1.0 / 60.0);
        assert_eq!(s.phase, Phase::Idle);
    }

    #[test]
    fn a_satellite_designation_marks_the_view_middle_on_confirming() {
        let her = Vec3::new(100.0, 8.0, -50.0);
        let mut posts = Vec::new();
        let mut s = Support::default();
        assert!(s.equip("Satellite Designator"));
        // It opens where she stood last.
        step(&mut s, Call::default(), her, &mut posts);
        s.phase = Phase::Designating {
            aim: Aim::Satellite,
            at: Vec2::new(her.x, her.z),
            open: 0.0,
            held: 0.0,
        };
        assert_eq!(s.looking(), Some(Vec2::new(100.0, -50.0)));
        let right = Call {
            steer: Vec2::new(1.0, 0.0),
            ..Call::default()
        };
        step(&mut s, right, her, &mut posts);
        let at = s.looking().unwrap();
        // Screen right is the world's -x.
        assert!(at.x < 100.0);
        press_fire(&mut s, her, &mut posts);
        assert_eq!(
            s.designated,
            Some(("Satellite Designator", Vec3::new(at.x, her.y, at.y)))
        );
        // The scripts take the designator back: nothing more to do.
        s.unequip();
        assert_eq!(s.phase, Phase::Idle);
    }
}
