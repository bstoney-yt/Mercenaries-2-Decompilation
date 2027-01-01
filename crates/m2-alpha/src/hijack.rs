//! Hijacking crewed vehicles, as the game's own hijack scripts play it.
//!
//! A vehicle whose template links a hijack entrance
//! ([`m2_engine::hijack`]) and has a crew can be hijacked: on foot within
//! reach of the entrance's hardpoint (the M1A2's `DriverHatch`), the use
//! key starts the entrance's script (`hijack_m1a2`) in a script host of
//! its own ([`m2_game::mission::Mission`], loaded in the background). The
//! script asks for buttons ([`m2_game::hijack::Minigame`]); the pad's face
//! buttons are [`Action::PadY`] and its kin, the left stick's pushes the
//! movement keys. Each character's action lasts as long as the clip the
//! game's animation tables give it ([`ClipTimes`]). Done, she drives the
//! vehicle; failed, she is let go beside it.
//!
//! A vehicle's crew is its template's riders ([`ParkedVehicle::crew`]):
//! the hijack throws out whoever has the driver's seat, and one without a
//! driver can't be hijacked. `--hijack-crew` (a testing aid) gives every
//! hijackable vehicle without one a driver of that template.
//!
//! Every rider of the vehicles near her is drawn in the seat its template
//! links (`SeatLink` and its hardpoint), playing the tables' `InVehicle`
//! `Idle` clip for that seat, as she sits driving ([`Rider`]); the driver
//! under a `DriverHatch` is inside, out of sight. From the data; the
//! 200 m reach is the people's.
//!
//! Her clips, the crewman's and the vehicle's play together. The
//! vehicle's clip moves its own nodes (the hatch thrown open). Her clips
//! play from the driver's seat's point, all in one place: from the ground
//! in front, up over the gun barrel (the line's caption: "climbing up
//! tank barrel"), to the roof the hatch hinges in. The crewman (drawn as a rider is, on his kind's
//! skeleton) plays his in the driver's seat, and in his struggle loop, where the
//! vehicle has one, his pelvis is at the hatch: half out of it
//! ([`m2_engine::hijack::crew_frame`]). The camera is
//! [`crate::hijack_camera`]'s. The scripts' own calls
//! to the HUD (the buttons to press) go to the game's HUD
//! ([`Hijacks::take_gui_calls`]).
//!
//! Provenance: which clips play is the tables' (from samples; the
//! crewman's by the driver's seat). Her clips play at the driver's
//! seat's point (from samples, playtest round): the scripts set her
//! `InVehicle`, and her clips' roots run on from one to the next in one
//! place whose origin is the seat's: put there, her feet start on the
//! ground in front of the hull (0.43 m up on the M1A1, 0.17 m on the
//! AMX30) and stand on the hatch's roof in her pistol loop (within
//! 0.05 m of the fit to the footage, 0.9 m under that roof on the M1A2,
//! 2.1 m on the AMX30), where the vehicle's origin had her first clip
//! 0.5 m (M1A1) and 1.8 m (AMX30) underground. The 360 code's placing
//! of a seated character was not traced. The crewman's clips are not cut
//! about the vehicle's origin (they play some 6 m behind a tank, 2.7 m
//! behind the M113, 3 m ahead of the bank truck): the 360 links him to
//! the hijack entrance (0x822A3098), whose hardpoint places them when it
//! agrees with the vehicle's own fit; else that fit does: his loop's
//! pelvis at the hatch (within 0.1 m on both tanks; inferred against the
//! footage), or without a loop of its own his first clip at the driver's
//! seat (inferred from the play log of 2026-12-24).
//!
//! [`ParkedVehicle::crew`]: crate::scene::ParkedVehicle::crew
//!
//! Inferred: she must stand within the entrance's radius plus [`SLACK`]
//! of the vehicle's hull, measured flat (a tank's hatch radius is 1 m, and
//! the hatch is on top of the hull, out of her reach on foot); of several
//! entrances (a helicopter's two doors), the nearest is taken.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use m2_assets::WadArchive;
use m2_assets::animation::{ANIMATION_TYPE, Clip};
use m2_assets::animation_table;
use m2_engine::Install;
use m2_engine::hijack::{HijackEntrance, awaits_hatch, crew_fit, crew_frame};
use m2_engine::seat_aim::{boarding_origin, hardpoint_place, seat_frame};
use m2_engine::vehicle_door::{Door, Step, Swing};
use m2_game::api::Command;
use m2_game::hijack::{ClipTimes, HijackCommand, Minigame};
use m2_game::mission::{GameData, Mission};
use m2_game::vehicle_state::VehicleCommand;
use m2_math::glam::{Mat4, Quat, Vec3};

use crate::game::Game;
use crate::gamehud::Plain;
use crate::input::{Action, Input};

/// The scripts run ten times a second, as the mission's do.
const STEP: f32 = 0.1;
/// Reach beyond the entrance's radius, metres, measured flat from the
/// hull.
pub const SLACK: f32 = 2.0;
/// How long an action lasts when its clip is unknown, seconds.
const UNKNOWN_CLIP: f64 = 2.0;
/// What the keyboard does for a hijack prompt ("E", "hold Space", "R and
/// F in turn"), for the HUD to write under the game's icon. `None` for a
/// button no key has.
pub fn key_hint(prompt: &Minigame, keys: &crate::input::Bindings) -> Option<String> {
    let key = |button: u32| -> Option<String> {
        let (action, _) = PAD.iter().find(|(_, b)| *b == button)?;
        keys.key_name(*action)
    };
    let first = *prompt.buttons.first()?;
    Some(match prompt.mode.as_str() {
        "hold" => format!("hold {}", key(first)?),
        "alternate" => {
            let second = *prompt.buttons.get(1)?;
            format!("{} and {} in turn", key(first)?, key(second)?)
        }
        _ => key(first)?,
    })
}

/// What the face buttons' keys do on foot, taken while a hijack runs.
const SHARED: [Action; 4] = [Action::Use, Action::MoveUp, Action::Reload, Action::Melee];

/// The pad, as the scripts number its buttons
/// ([`m2_game::hijack::BUTTONS`]).
const PAD: [(Action, u32); 8] = [
    (Action::PadY, 5),
    (Action::PadA, 6),
    (Action::PadX, 7),
    (Action::PadB, 8),
    (Action::MoveLeft, 9),
    (Action::MoveRight, 10),
    (Action::MoveForward, 11),
    (Action::MoveBack, 12),
];

struct Loaded {
    mission: Mission,
    clips: ClipTimes,
}

/// The hijack scripts' calls to the HUD (`MrxGuiHudActionHijack.ShowButton`
/// and its kin, `MrxGuiManager.ToggleHud`), which run in the game HUD's own
/// Lua state: kept in `__m2_gui_calls` (module, method, then the call's
/// plain arguments, `n` of them) for [`take_gui_calls`]. The mission's
/// scripts play one too ([`crate::ridehijack`]); their `ToggleHud` goes to
/// the HUD by the mission's own wrapper (`__m2_wrap_dialogs`), and twice
/// would leave the HUD asleep.
const GUI_CALLS: &str = r##"
__m2_gui_calls = __m2_gui_calls or {}
local function record(module, method, f)
    local wrapped = function(...)
        local call = { module, method, n = select("#", ...) }
        for i = 1, call.n do
            local v = select(i, ...)
            if type(v) ~= "function" and type(v) ~= "table" then call[i + 2] = v end
        end
        table.insert(__m2_gui_calls, call)
        if #__m2_gui_calls > 64 then table.remove(__m2_gui_calls, 1) end
        if type(f) == "function" then return f(...) end
    end
    __m2_gui_wrapped = __m2_gui_wrapped or setmetatable({}, { __mode = "k" })
    __m2_gui_wrapped[wrapped] = true
    return wrapped
end
-- Wraps the module's functions where they are: the scripts import the
-- game's own module (over any table put here before), so this runs again
-- as they go.
local function wrap(module, methods)
    local m = _G[module]
    if type(m) ~= "table" then
        m = {}
        rawset(_G, module, m)
    end
    for _, method in ipairs(methods) do
        local f = m[method]
        if not (__m2_gui_wrapped and __m2_gui_wrapped[f]) then
            rawset(m, method, record(module, method, f))
        end
    end
end
wrap("MrxGuiHudActionHijack", { "ShowButton", "HideButton", "ShowFail", "SetDisplayVisible",
    "SetDisplayButton", "SetDisplayMashAnimation" })
if not rawget(_G, "__m2_wrap_dialogs") then wrap("MrxGuiManager", { "ToggleHud" }) end
"##;

/// A call the hijack scripts made to the HUD ([`GUI_CALLS`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GuiCall {
    /// `MrxGuiHudActionHijack`, `MrxGuiManager`.
    pub module: String,
    pub method: String,
    /// Its arguments, nil ones in place.
    pub args: Vec<Plain>,
}

/// Has the scripts of `lua` keep their hijacks' calls to the HUD
/// ([`GUI_CALLS`]).
pub fn keep_gui_calls(lua: &mlua::Lua) {
    if let Err(e) = lua.load(GUI_CALLS).set_name("=m2-gui calls").exec() {
        eprintln!("hijacks: HUD calls not kept: {e}");
    }
}

/// The calls kept since the last time, oldest first; none from scripts
/// not told to keep them ([`keep_gui_calls`]).
pub fn take_gui_calls(lua: &mlua::Lua) -> Vec<GuiCall> {
    let globals = lua.globals();
    let Ok(Some(calls)) = globals.raw_get::<Option<mlua::Table>>("__m2_gui_calls") else {
        return Vec::new();
    };
    let out = calls
        .sequence_values::<mlua::Table>()
        .flatten()
        .map(|t| {
            let n: i64 = t.get("n").unwrap_or(0);
            GuiCall {
                module: t.get(1).unwrap_or_default(),
                method: t.get(2).unwrap_or_default(),
                args: (1..=n)
                    .map(|i| Plain::of(&t.get(i + 2).unwrap_or(mlua::Value::Nil)))
                    .collect(),
            }
        })
        .collect();
    let _ = globals.raw_set("__m2_gui_calls", lua.create_table().ok());
    out
}

enum State {
    Loading(Receiver<Result<(GameData, ClipTimes), String>>),
    Ready(Box<Loaded>),
    Failed,
}

/// A vehicle she could hijack now.
#[derive(Clone, Debug)]
struct Candidate {
    vehicle: usize,
    template: String,
    entrance: HijackEntrance,
    crew: String,
    /// The entrance's door ([`HijackEntrance::point`]), in the world.
    at: Vec3,
    /// The entrance's own hardpoint ([`HijackEntrance::hardpoint`]), the
    /// vehicle's space.
    entrance_at: Option<(Vec3, Quat)>,
}

/// A hijack under way.
struct Active {
    vehicle: usize,
    /// Her, as the scripts know her.
    hero: u32,
    /// The vehicle's `VehicleAnimationSet`, which picks the clips.
    set: Option<(u32, u32)>,
    /// Characters' actions and when they end (the scripts' time).
    actions: Vec<(u32, f64)>,
    /// Pad buttons held, as the scripts were last told.
    held: Vec<u32>,
    /// Her hijack clip playing (an index into her rig's clips), while the
    /// vehicle carries her.
    clip: Option<usize>,
    /// The scripts broke her hold off (`Vehicle.HijackAbort`).
    aborted: bool,
    /// The vehicle's model space from its pistol prop's parent node: the
    /// vehicle's clips carry the pistol she holds.
    pistol_parent: Option<Mat4>,
    /// The vehicle's hijack clip playing alongside hers.
    vehicle_clip: Option<Clip>,
    /// Her clips' height above the vehicle's origin (the AMX30's are cut
    /// ~1.2 m below its deck, the M1A2's on it), one for the whole hijack
    /// from her first clip, and that clip, played unlifted on the ground.
    lift: Option<f32>,
    first: Option<usize>,
    /// Whether the scripts last showed or hid her (`SetVisible`).
    shown: Option<bool>,
    /// The vehicle, as the scripts know it.
    vehicle_guid: u32,
    /// The crewman, as the scripts know him, and his template.
    crewman: u32,
    crew: String,
    /// The crewman drawn playing his hijack clips, once one binds.
    hijackee: Option<Hijackee>,
    /// His clip while his model loads (hash, looped, seconds since).
    pending: Option<(u32, bool, f32)>,
    /// The height of the roof the hijack's hatch is set in (the vehicle's
    /// space): where its clip's hatch hinges.
    roof: Option<f32>,
    /// Where that hatch hinges (the vehicle's space).
    hatch: Option<Vec3>,
    /// The crewman's struggle loop, where the tables give the vehicle one
    /// of its own, and his clip sitting in the driver's seat.
    crew_loop: Option<u32>,
    crew_idle: Option<u32>,
    /// His pelvis in the middle of his first clip, as it is cut, and how
    /// many clips he has been given.
    crew_first: Option<Vec3>,
    crew_clips: u32,
    /// Whether the vehicle's clip has been looked through for its hatch.
    hatch_sought: bool,
    /// The hijack entrance's hardpoint ([`Candidate::entrance_at`]).
    entrance_at: Option<(Vec3, Quat)>,
    /// Where his clips' origin goes, the vehicle's space ([`crew_frame`]).
    crew_offset: Option<Mat4>,
    /// The lift worked out ahead from her pistol loop, once.
    lift_known: Option<f32>,
    /// The lifts that put her feet on the hatch's roof in her clips holding
    /// the pistol (hand-to-pistol height straying under [`GRIP_SPREAD`]).
    grips: Vec<f32>,
    /// The vehicle's own nodes (local transforms and parents), for its
    /// hijack clip to move (the hatch thrown open), and when that clip
    /// started (seconds, the scripts' time).
    vehicle_nodes: Option<VehicleNodes>,
    vehicle_started: f64,
    /// The camera on her ([`crate::hijack_camera`]).
    camera: crate::hijack_camera::HijackCamera,
}

/// The crewman a hijack throws out, drawn as a rider of the vehicle is.
struct Hijackee {
    kind: usize,
    outfit: Vec<bool>,
    /// His rig, holding only the clip playing.
    rig: crate::scene::Rig,
    /// Whether the scripts last showed him (`SetVisible`).
    shown: bool,
}

/// A vehicle model's nodes: each one's transform to its parent, and its
/// parent.
struct VehicleNodes {
    locals: Vec<Mat4>,
    parents: Vec<Option<u16>>,
    names: Vec<u32>,
}

/// What the HUD shows of a hijack.
#[derive(Clone, Debug, PartialEq)]
pub struct HijackView {
    /// The vehicle's template (`M1A2`): the game's prompt is `Hijack %s`.
    pub vehicle: String,
    /// A hijack is under way (else she is only in reach of one).
    pub running: bool,
    /// The buttons the script waits on.
    pub prompts: Vec<Minigame>,
}

pub struct Hijacks {
    state: State,
    lag: f32,
    /// A testing aid: every hijackable vehicle without a driver is driven
    /// by this human template (`--hijack-crew`).
    pub crew: Option<String>,
    /// Hijackable templates by model hash: the name and entrances of the
    /// first by name.
    by_model: Option<HashMap<u32, (String, Vec<HijackEntrance>)>>,
    /// Models' hardpoints (model, name hash), model space.
    points: HashMap<(u32, u32), Option<(Vec3, Quat)>>,
    near: Option<Candidate>,
    active: Option<Active>,
    /// Each vehicle's driver's seat, once looked up, by its model and
    /// label (its template's name, which picks the seat).
    seats: HashMap<(u32, String), Option<Seat>>,
    /// Whether the hijack scripts left her seen or hidden in a vehicle
    /// (by the same key as [`Hijacks::seats`]), over the seat's own guess
    /// ([`Seat::shown`]).
    scripts_shown: HashMap<(u32, String), bool>,
    /// Seconds since she went down seated, while she is down (her
    /// [`seated_death`] clips).
    seated_dead: Option<f32>,
    /// Vehicles (index, model) whose parts are set as their templates say.
    dressed: std::collections::HashSet<(usize, u32)>,
    /// How far the reused slots are read ([`Scene::reused_since`]).
    reused_seen: usize,
    /// Riders' seats, by the vehicle's model and label and the seat.
    rider_seats: HashMap<(u32, String, u32), Option<Seat>>,
    /// Seated clips read for riders, by hash.
    rider_clips: HashMap<u32, Option<Clip>>,
    /// Seated clips (hash) that don't bind to a people's kind (index).
    rider_unbound: std::collections::HashSet<(u32, usize)>,
    /// The riders' looks, by vehicle (index, model) and seat: kept while
    /// the vehicle is.
    rider_looks: HashMap<(usize, u32, u32), Vec<bool>>,
    /// The seats of props' riders ([`Hijacks::seat_prop_riders`]), by
    /// the prop's model, its template and the seat.
    prop_seats: HashMap<(u32, u32, u32), Option<Seat>>,
    /// Gunners of emplaced guns killed, until the scripts have them dead.
    dead_gunners: std::collections::HashSet<u32>,
    /// Her seat idle on the emplaced gun she mans, by the gun's seat key
    /// ([`Hijacks::seat_manned`]).
    manned_idle: Option<((u32, u32, u32), m2_engine::seat_aim::SeatIdle)>,
    /// The looks of props' riders, by the rider's guid.
    prop_looks: HashMap<u32, Vec<bool>>,
    /// The latest riders' tally, and the last one written to the log.
    pub riders: RiderTally,
    told_riders: RiderTally,
    /// Vehicles' doors swinging or standing open, by the vehicle (index)
    /// and the door's `Name` ([`m2_engine::vehicle_door`]).
    doors: HashMap<(usize, u32), (Door, Swing)>,
    /// Clips' door events (seconds in, open or shut), by clip hash.
    door_events: HashMap<u32, Vec<(f32, bool)>>,
    /// Which way `SteerSweep` clips turn her hands
    /// ([`crate::bars::hands_turn`]), by clip hash.
    sweep_turns: HashMap<u32, Option<f32>>,
    /// The bike (index) whose steering parts were told last
    /// ([`crate::bars::line`]), while she is on it.
    told_bike: Option<usize>,
    /// Tells what her hands and a bike's bars are held at.
    bike_hands: crate::bars::HandsLog,
}

/// Riders are drawn in vehicles this near her, metres (as far as people
/// on foot are drawn, [`crate::npc::DRAW_DISTANCE`]).
const RIDER_DISTANCE: f32 = crate::npc::DRAW_DISTANCE;

/// Someone drawn sitting in a vehicle: one of its template's riders
/// ([`ParkedVehicle::crew`]), in the seat its `SeatLink` names, playing the
/// tables' `InVehicle` `Idle` clip for that seat, as she sits driving.
///
/// [`ParkedVehicle::crew`]: crate::scene::ParkedVehicle::crew
#[derive(Clone, Debug)]
pub struct Rider {
    /// Index into the scene's vehicles (unused for one on a prop).
    pub vehicle: usize,
    /// The layer object they sit on instead of a vehicle (a building:
    /// the PMC HQ interior's starter), by guid
    /// ([`crate::scene::Scene::prop_crews`]).
    pub prop: Option<u32>,
    /// The scripts' guid for the rider, when known (a prop's crew: Fiona,
    /// whom a briefing's clips play on, [`crate::raw`]).
    pub guid: Option<u32>,
    /// The seat, by its name's hash (`seat_driver`).
    pub seat: u32,
    /// Index into the people's kinds: whom they are drawn as.
    pub kind: usize,
    /// Their rig, holding only the seated clip.
    pub rig: crate::scene::Rig,
    /// Their look ([`crate::npc::Npc::outfit`]).
    pub outfit: Vec<bool>,
    /// Model to world: the clip's origin on the seat, with the vehicle's
    /// whole turn.
    pub frame: Mat4,
    /// Their body in that frame ([`seated_body`]).
    pub body: m2_engine::weapons::SeatedBody,
    /// On a seat idle seat whose clips all bound (their rig's clips then
    /// the seated one, the three aim clips and the two step clips): the
    /// 360's seat idle ([`rider_place`]).
    pub seat_idle: Option<m2_engine::seat_aim::SeatIdle>,
}

/// A vehicle's rider killed in their seat, while their death plays there
/// ([`m2_engine::seats::DieAction`]).
#[derive(Debug)]
pub struct DyingRider {
    pub rider: Rider,
    /// Their template.
    who: String,
    action: m2_engine::seats::DieAction,
    /// Their death's clip in the rig, and how much of it is left, seconds:
    /// with none it is over at once.
    clip: usize,
    left: f32,
    /// Where their clips' origin goes, and how it is turned: the
    /// vehicle's model space, under the seat's carrying parts.
    at: Vec3,
    turn: Quat,
}

/// What of a dying rider's body is still to come after `dt` more seconds:
/// `Some` left of the clip, `None` once it is over.
fn death_left(left: f32, dt: f32) -> Option<f32> {
    Some(left - dt).filter(|l| *l > 0.0)
}

/// Where the gun of a rider killed at `seat` (in the world) lies: on the
/// ground beside their vehicle (at `at`, hull `(lo, hi)`), on their side
/// of it. Invented: the 360 gives it a body of its own where it was held,
/// thrown up at 2 m/s (0x8228F170, 0x820C77A4), and it lies where it
/// lands; a pickup here has none, and on the seat it would hang in the
/// air as the vehicle drives on.
fn gun_lands(physics: &m2_engine::Physics, at: Mat4, (lo, hi): (Vec3, Vec3), seat: Vec3) -> Vec3 {
    let p = at.inverse().transform_point3(seat);
    let x = if p.x < (lo.x + hi.x) * 0.5 {
        lo.x - GUN_CLEAR
    } else {
        hi.x + GUN_CLEAR
    };
    let from = at.transform_point3(Vec3::new(x, p.y.max(hi.y), p.z));
    match physics.cast_ray(from, Vec3::NEG_Y, 30.0) {
        Some((d, _)) => from - Vec3::Y * d,
        None => at.transform_point3(Vec3::new(x, 0.0, p.z)),
    }
}

/// How far off the hull a crewman's gun lies, metres (invented).
const GUN_CLEAR: f32 = 0.4;

/// Where a rider's clip goes on its seat (the vehicle's or prop's model
/// space), posing their rig. On a seat idle seat ([`Rider::seat_idle`]):
/// the aim clips by the turret's angles (`aim`: its yaw bone's place and
/// its yaw and pitch, from [`m2_engine::VehicleSpec::aimer_of_seat`]; a
/// gun no one turns stands at rest, angles 0), as her own seat idle
/// ([`Hijacks::seat_manned`]). Otherwise the seated clip, as before.
fn rider_place(
    rig: &mut crate::scene::Rig,
    idle: Option<&mut m2_engine::seat_aim::SeatIdle>,
    seat: Seat,
    aim: Option<(Vec3, (f32, f32))>,
    dt: f32,
) -> Mat4 {
    rig.seat_blend = None;
    let clips = seat.aims.filter(|_| rig.clips.len() >= 6).map(|a| {
        let find = |h: u32| {
            rig.clips
                .iter()
                .skip(6)
                .position(|c| c.hash == h)
                .map(|i| i + 6)
        };
        SeatIdleClips {
            aims: [1, 2, 3],
            steps: [4, 5],
            layers: a.layers.map(|l| l.and_then(find)),
        }
    });
    match idle.zip(clips) {
        Some((idle, clips)) => {
            let gun = aim.unwrap_or((seat.at, (0.0, 0.0)));
            seat_idle_frame(rig, idle, clips, seat, gun, false, dt).0
        }
        None => {
            rig.advance(dt);
            seat_frame(seat.at, seat.turn, seat_offset(rig, 0))
        }
    }
}

/// The health gunner `rider` of an emplaced gun had left when last seated,
/// if he was.
fn health_left(before: &[crate::combat::RiderSpot], rider: u32) -> Option<f32> {
    let his = |s: &&crate::combat::RiderSpot| s.prop.is_some_and(|p| p.1 == rider);
    before.iter().find(his).map(|s| s.hp)
}

/// The body of a rider in the pose `rig` has now
/// ([`m2_engine::weapons::SeatedBody`]); the read one for a skeleton
/// without the nodes it goes by.
fn seated_body(rig: &crate::scene::Rig) -> m2_engine::weapons::SeatedBody {
    use m2_engine::death::{PELVIS_NODE, UPPER_NODE};
    let find = |h: u32| rig.skeleton.name_hashes.iter().position(|&n| n == h);
    let (Some(upper), Some(pelvis)) = (find(UPPER_NODE), find(PELVIS_NODE)) else {
        return m2_engine::weapons::SeatedBody::READ;
    };
    let nodes = rig.posed().0;
    let at = |i: usize| nodes[i].w_axis.truncate();
    m2_engine::weapons::SeatedBody::of(at(upper), at(pelvis))
}

/// How the riders of the vehicles near her came out, for the log: seats
/// asked for, drawn, and why the rest were not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RiderTally {
    pub seats: usize,
    pub drawn: usize,
    pub no_seat: usize,
    pub no_kind: usize,
    pub no_clip: usize,
    pub hidden: usize,
}

/// Where and how she sits driving a vehicle.
#[derive(Clone, Copy, Debug)]
struct Seat {
    /// Her `InVehicle` `Idle` clip for the vehicle's animation set.
    clip: u32,
    /// The seat, model space: her clip's origin goes there.
    at: Vec3,
    /// How the seat's hardpoint is turned in the model: her clip is turned
    /// so too. From the 360 code: whoever sits is linked to the seat's
    /// hardpoint and each frame takes that node's whole transform, its
    /// turn with its place (`LinkPlace_Children` 0x8225D6E8).
    turn: Quat,
    /// She can be seen there: not inside, under a hatch. The vehicle's
    /// entrance being a `DriverHatch` says so ([`find_seat`]); the hijack
    /// scripts' showing or hiding her goes over it
    /// ([`Hijacks::scripts_shown`]).
    shown: bool,
    /// The vehicle's `VehicleAnimationSet` class and name, which pick its
    /// clips in the tables.
    set: (u32, u32),
    /// The seat's `InVehicle` steering clips, by [`STEER_ACTIONS`]: turned
    /// 45 and 90 degrees to the left, then to the right (none where the
    /// tables give the seat none).
    steer: [Option<u32>; 4],
    /// The seat's `InVehicle` `SteerSweep` clip, when its vehicle sweeps
    /// ([`sweeps`]): held at the steer's [`sweep_weight`] through it.
    sweep: Option<u32>,
    /// The seat's `InVehicle` `Die` and `Dead` clips ([`DEATH_ACTIONS`]):
    /// killed seated she plays the first once, then holds the second
    /// ([`seated_death`]).
    death: [Option<u32>; 2],
    /// A gunner's seat's seat idle clips, where its `InVehicle` `Idle`
    /// handle builds the seat idle sub-graph ([`seat_aims`]).
    aims: Option<SeatAims>,
}

/// The `InVehicle` `Idle` handles that build the 360's seat idle
/// sub-graph (0x82420A00, `AnimSeatIdle_Create` 0x827FDBA0) instead of
/// one clip. From samples (the install's stance and action table, 2026-12-10):
/// 0xE22B6FE7 on six seats (`1b217b8a`, the M151's gunner's, among
/// them) and 0x847AD822 on five (`3a7f35d1`, the emplaced guns', among
/// them); the drive-by's 0x1BEB81AA on seat `12531eb9`, whose three
/// clips no vehicle table row gives.
pub const SEAT_IDLE_HANDLES: [u32; 2] = [0x847a_d822, 0xe22b_6fe7];

/// A seat's seat idle clips ([`Seat::aims`]): where the stance and
/// action table gives seat `link` an `InVehicle` `Idle` handle of
/// [`SEAT_IDLE_HANDLES`], the vehicle table's clip for each of the
/// sub-graph's three aim handles and two step handles in animation set
/// `set`, the seat's own row or one for any seat. All five or none.
fn seat_aims(clips: &ClipTimes, link: Option<u32>, set: (u32, u32)) -> Option<SeatAims> {
    let (actions, vehicles) = clips.tables.as_ref()?;
    let handle = animation_table::seat_handle(actions, "InVehicle", "Idle", link)?;
    if !SEAT_IDLE_HANDLES.contains(&handle) {
        return None;
    }
    let clip = |h| {
        animation_table::seat_handle_clip_row(vehicles, h, set, link)
            .or_else(|| animation_table::seat_handle_clip_row(vehicles, h, set, None))
            .map(|(c, _)| c)
    };
    let [a, b, c] = m2_engine::seat_aim::SEAT_IDLE.map(clip);
    let [d, e] = m2_engine::seat_aim::SEAT_STEPS.map(clip);
    Some(SeatAims {
        aims: [a?, b?, c?],
        steps: [d?, e?],
        layers: m2_engine::seat_aim::SEAT_LAYERS.map(clip),
    })
}

/// A gunner's seat's seat idle clips ([`seat_aims`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeatAims {
    /// The three aim clips, [`m2_engine::seat_aim::SEAT_IDLE`] order.
    aims: [u32; 3],
    /// The two step clips, [`m2_engine::seat_aim::SEAT_STEPS`] order.
    steps: [u32; 2],
    /// The fidget and firing layers' clips, where the seat has them
    /// ([`m2_engine::seat_aim::SEAT_LAYERS`]).
    layers: [Option<u32>; 2],
}

/// A seat idle's clips as indices into the rig's clips.
#[derive(Clone, Copy, Debug)]
struct SeatIdleClips {
    aims: [usize; 3],
    steps: [usize; 2],
    layers: [Option<usize>; 2],
}

/// Poses `rig` by the seat idle `state` for one step of `dt` seconds
/// ([`m2_engine::seat_aim`]): the aim clips by the turret's `angles`
/// (yaw, pitch), the step clip on the legs, the fidget and (while
/// `firing`) the firing layer, and gives where the clip goes on the
/// seat: turned by the gunner's heading about the yaw bone at `pivot`
/// from how he sits at rest on `seat`. Also the step clip that starts now, if any.
fn seat_idle_frame(
    rig: &mut crate::scene::Rig,
    state: &mut m2_engine::seat_aim::SeatIdle,
    clips: SeatIdleClips,
    seat: Seat,
    (pivot, (yaw, pitch)): (Vec3, (f32, f32)),
    firing: bool,
    dt: f32,
) -> (Mat4, Option<usize>) {
    let length = |c: usize| rig.clips[c].info.duration;
    let (pose, started) = state.tick(yaw, pitch, clips.steps.map(length), dt);
    let layers = state.layers(clips.layers.map(|c| c.map(length)), firing, dt);
    let middle = clips.aims[1];
    rig.animator.play(middle);
    rig.animator.seek(pose.sweep * length(middle));
    rig.seat_blend = Some(crate::scene::SeatBlend {
        aims: clips.aims,
        weights: pose.weights,
        at: pose.sweep,
        step: pose.step.map(|l| (clips.steps[l.clip], l.time, l.weight)),
        layers: [0, 1].map(|k| clips.layers[k].zip(layers[k]).map(|(c, (t, w))| (c, t, w))),
    });
    let at = m2_engine::seat_aim::seat_place(seat.at, pivot, pose.heading);
    (
        seat_frame(
            at,
            Quat::from_rotation_y(pose.heading) * seat.turn,
            seat_offset(rig, middle),
        ),
        started,
    )
}

/// The body of `r`, a `who` killed in their seat, leaves it where they
/// are, limp from the pose they are in, at `velocity`. False when their
/// kind isn't in.
fn body_falls(game: &mut Game, who: &str, r: &Rider, velocity: Vec3) -> bool {
    let world = game.scene.world.as_ref();
    let model = world.and_then(|w| w.index.template_db.get(who)?.model);
    let at = r.frame.transform_point3(Vec3::ZERO);
    let ahead = r.frame.transform_vector3(Vec3::Z);
    let facing = ahead.x.atan2(ahead.z);
    let pose = r.rig.posed().0.iter().map(|m| r.frame * *m).collect();
    let people = &mut game.scene.people;
    let outfit = Some(r.outfit.clone());
    people.fall_dead(who, model, outfit, (at, facing), (pose, velocity))
}

/// The seated death's actions: `InVehicle` `Die`, whose `Complete` goes
/// to `InVehicle` `Dead` (the game's human state table). Both are in the
/// `InVehicle` stance with ragdoll mode `NONE`: she dies and stays in the
/// seat, animated, not limp.
pub const DEATH_ACTIONS: [&str; 2] = ["Die", "Dead"];

/// Which of a seated death's clips plays `t` seconds into it, as an index
/// into [`DEATH_ACTIONS`] (`Die` of `die` seconds, then `Dead`), with
/// whether it plays once: `Die` once until it is over, then `Dead` looped;
/// with no `Dead` clip the `Die` holds its last frame; with no `Die`, the
/// `Dead` from the start. `None` with neither.
pub fn seated_death(die: Option<f32>, dead: bool, t: f32) -> Option<(usize, bool)> {
    match (die, dead) {
        (Some(length), true) if t >= length => Some((1, false)),
        (Some(_), _) => Some((0, true)),
        (None, true) => Some((1, false)),
        (None, false) => None,
    }
}

/// The seat's clip for `InVehicle` action `action`, by the tables, where
/// the vehicle table's row names the vehicle or its class: the catch-all
/// row 1's clip is no clip of that action's (the seats example finds every
/// seat without one of its own falling there). The seat's own row first,
/// then the seat-less query's.
fn seat_action_clip(
    clips: &ClipTimes,
    link: Option<u32>,
    set: (u32, u32),
    action: &str,
) -> Option<u32> {
    let (actions, vehicles) = clips.tables.as_ref()?;
    let row =
        |seat| animation_table::seat_clip_row(actions, vehicles, "InVehicle", action, set, seat);
    let (clip, r) = row(link).or_else(|| row(None))?;
    let named = |c: &str| {
        vehicles
            .column(c)
            .and_then(|c| vehicles.cell(r, c))
            .is_some_and(|v| v != animation_table::ANY)
    };
    (named("VehicleName") || named("VehicleClass")).then_some(clip)
}

/// The animation set classes and names whose seats sweep the wheel
/// rather than take the banded steering clips. From the 360 code: a boat
/// (physics kind 10) whose set's class is `0x2318B429` or name one of the
/// four below (0x822A66A0), or a car (kind 2) whose set's class is
/// `0xA14A4912` (0x822A6538).
const SWEEP_BOAT_CLASS: u32 = 0x2318_B429;
const SWEEP_BOAT_NAMES: [u32; 4] = [0x6A77_E320, 0xCDB2_EC38, 0xC49E_3E3F, 0x072C_3307];
const SWEEP_CAR_CLASS: u32 = 0xA14A_4912;

/// Whether a vehicle of kind `kind` (the catalogue's: `boat`, `car`...)
/// whose seat set is `set` (class, name) sweeps its wheel (0x822A66A0,
/// 0x822A6538).
pub fn sweeps(kind: &str, set: (u32, u32)) -> bool {
    match kind {
        m2_engine::vehicle::BOAT => set.0 == SWEEP_BOAT_CLASS || SWEEP_BOAT_NAMES.contains(&set.1),
        "tank" | m2_engine::vehicle::HELICOPTER => false,
        _ => set.0 == SWEEP_CAR_CLASS,
    }
}

/// How far through the `SteerSweep` clip the wheel stands, 0 (full one
/// way) to 1, for steer `s` (-1 to 1, positive left). From the 360 code
/// (0x8229BC50 with the sweep flag): the steering angle clamped to 45
/// degrees either way (0x82DE2F3C x 0x82B7C5EC), over 45 degrees, plus
/// 1, halved, set on the person's node (0x82287350). The angle is the
/// boat's (its physics' slot 0x13C) or the car's steering wheel's
/// (+0x84), which is ported for motorbikes ([`crate::bars::hands_at`]).
/// Inferred: for any other car its front wheel's own angle, for a boat the
/// steer's share of 45 degrees.
pub fn sweep_weight(s: f32) -> f32 {
    (s.clamp(-1.0, 1.0) + 1.0) * 0.5
}

/// The `Idle` action's name hash, which a seat's own clip plays under.
const IDLE_ACTION: u32 = m2_engine::blend::action::IDLE;

/// The seated driver's steering actions, as [`steer_band`] numbers them.
pub const STEER_ACTIONS: [&str; 4] = ["SteerLeft45", "SteerLeft90", "SteerRight45", "SteerRight90"];

/// Which steering action a driver's steer `s` (-1 to 1, positive to the
/// left) asks for: `None` for `SteerZero` (back to `Idle`), else its
/// index in [`STEER_ACTIONS`]. From the 360 code (0x8229BC50, the steer
/// event of a seat whose vehicle's animation set does not sweep): -0.1 to
/// 0.1 (`0x820B7FC4`, `0x820BB468`) is straight; up to 0.8 (`0x820B8034`)
/// a 45, past it a 90, to the left for positive, to the right for
/// negative (-0.8, `0x820F930C`).
pub fn steer_band(s: f32) -> Option<usize> {
    if (-0.1..=0.1).contains(&s) {
        None
    } else if s > 0.1 {
        Some(if s <= 0.8 { 0 } else { 1 })
    } else {
        Some(if s >= -0.8 { 2 } else { 3 })
    }
}

impl Hijacks {
    /// Starts reading the scripts and the clips' lengths from `install`
    /// in the background.
    pub fn start(install: &Install, crew: Option<String>) -> Self {
        let wad = install.data.join("vz.wad");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let load = || -> Result<(GameData, ClipTimes), String> {
                let open = || -> Result<WadArchive<BufReader<File>>, String> {
                    let f = File::open(&wad).map_err(|e| format!("{}: {e}", wad.display()))?;
                    WadArchive::open(BufReader::new(f)).map_err(|e| e.to_string())
                };
                let mut w = open()?;
                let data = GameData::read(&mut w).map_err(|e| e.to_string())?;
                let clips = ClipTimes::read(&mut open()?).map_err(|e| e.to_string())?;
                Ok((data, clips))
            };
            let _ = tx.send(load());
        });
        Self::with(State::Loading(rx), crew)
    }

    fn with(state: State, crew: Option<String>) -> Self {
        Self {
            state,
            lag: 0.0,
            crew,
            by_model: None,
            points: HashMap::new(),
            near: None,
            seats: HashMap::new(),
            scripts_shown: HashMap::new(),
            seated_dead: None,
            dressed: Default::default(),
            reused_seen: 0,
            rider_seats: HashMap::new(),
            rider_clips: HashMap::new(),
            rider_unbound: Default::default(),
            rider_looks: HashMap::new(),
            prop_seats: HashMap::new(),
            dead_gunners: Default::default(),
            manned_idle: None,
            prop_looks: HashMap::new(),
            riders: RiderTally::default(),
            told_riders: RiderTally::default(),
            doors: HashMap::new(),
            door_events: HashMap::new(),
            sweep_turns: HashMap::new(),
            told_bike: None,
            bike_hands: Default::default(),
            active: None,
        }
    }

    /// The hijack in reach or under way, for the HUD.
    pub fn view(&self) -> Option<HijackView> {
        let State::Ready(l) = &self.state else {
            return None;
        };
        if self.active.is_some() {
            let vehicle = self
                .near
                .as_ref()
                .map(|c| c.template.clone())
                .unwrap_or_default();
            return Some(HijackView {
                vehicle,
                running: true,
                prompts: l.mission.minigames(),
            });
        }
        self.near.as_ref().map(|c| HijackView {
            vehicle: c.template.clone(),
            running: false,
            prompts: Vec::new(),
        })
    }

    /// The hijack scripts' calls to the HUD since the last time, oldest
    /// first.
    pub fn take_gui_calls(&self) -> Vec<GuiCall> {
        let State::Ready(l) = &self.state else {
            return Vec::new();
        };
        let lua = l.mission.lua();
        // Again, over the modules the scripts have imported since.
        keep_gui_calls(lua);
        take_gui_calls(lua)
    }

    /// Runs before the game's own tick: takes the use key when a hijack
    /// is in reach, and the pad's buttons while one is under way.
    pub fn tick(&mut self, game: &mut Game, input: &mut Input, dt: f32) {
        if let State::Loading(rx) = &self.state {
            match rx.try_recv() {
                Ok(Ok((data, clips))) => match Mission::new(data, game.scene.hero.name(), [0.0; 3])
                {
                    Ok(mut mission) => {
                        eprintln!("hijacks: scripts loaded");
                        crate::mission::set_hero(
                            &mut mission,
                            game.scene.hero,
                            game.combat.max_hp,
                            "hijacks",
                        );
                        keep_gui_calls(mission.lua());
                        self.state = State::Ready(Box::new(Loaded { mission, clips }));
                    }
                    Err(e) => {
                        eprintln!("hijacks: could not start the scripts: {e}");
                        self.state = State::Failed;
                    }
                },
                Ok(Err(e)) => {
                    eprintln!("hijacks: could not load the scripts: {e}");
                    self.state = State::Failed;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.state = State::Failed,
            }
        }
        game.hijack_near = None;
        // No other vehicle takes the slot of the one she is hijacking.
        game.scene.hijacked_slot = self.active.as_ref().map(|a| a.vehicle);
        if !matches!(self.state, State::Ready(_)) {
            drain(input);
            return;
        }
        if self.by_model.is_none()
            && let Some(world) = &game.scene.world
        {
            let by_model = hijackable(&world.index.template_db);
            // Crewed, these are taken by their hijack alone.
            game.hijack_only = by_model.keys().copied().collect();
            self.by_model = Some(by_model);
        }
        if self.active.is_some() {
            self.pad(input);
        } else {
            drain(input);
            self.near = self.find(game);
            game.hijack_near = self.near.as_ref().map(|c| c.vehicle);
            // In reach, the crewman's model is asked for: it takes some
            // seconds to come in, and he is drawn once it has.
            if let Some(c) = &self.near {
                let _ = crew_kind(game, &c.crew);
            }
            // The use key, or the grappling hook having pulled her to a
            // helicopter's entrance ([`crate::grapple`]).
            let handed = std::mem::take(&mut game.grapple_handoff);
            // With the support menu or view up the key is theirs, and
            // she starts nothing.
            let hers = !game.support.keeps_keys();
            if self.near.is_some() && (handed || (hers && input.take_pressed(Action::Use))) {
                self.begin(game);
            } else if handed {
                eprintln!("grapple: no hijack in reach at the entrance");
            }
        }
        let State::Ready(l) = &mut self.state else {
            return;
        };
        if self.active.is_none() {
            return;
        }
        self.lag += dt;
        while self.lag >= STEP {
            self.lag -= STEP;
            l.mission.tick(f64::from(STEP));
            for line in l.mission.take_log() {
                eprintln!("hijack: {line}");
            }
            let commands = l.mission.take_commands();
            if !follow(
                &mut self.active,
                &mut self.scripts_shown,
                &l.clips,
                &mut l.mission,
                commands,
                game,
            ) {
                self.active = None;
                game.input_locked = false;
                return;
            }
        }
    }

    /// Feeds the pad's presses and holds to the scripts.
    fn pad(&mut self, input: &mut Input) {
        let (State::Ready(l), Some(a)) = (&mut self.state, &mut self.active) else {
            return;
        };
        for (action, button) in PAD {
            if input.take_pressed(action) {
                eprintln!("hijack: button {button} pressed ({action:?})");
                l.mission.press(button);
            }
            let down = input.held(action);
            if down != a.held.contains(&button) {
                l.mission.hold(button, down);
                if down {
                    a.held.push(button);
                } else {
                    a.held.retain(|&b| b != button);
                }
            }
        }
        // The face buttons share their keys with what they do on foot
        // (use, jump, reload, melee): mid-hijack those presses are hers.
        for action in SHARED {
            input.take_pressed(action);
        }
    }

    /// The nearest crewed, hijackable vehicle whose entrance she is in
    /// reach of, on foot.
    fn find(&mut self, game: &mut Game) -> Option<Candidate> {
        let by_model = self.by_model.as_ref()?;
        if !game.on_foot {
            return None;
        }
        let player = game.scene.player.as_ref().filter(|p| p.driving.is_none())?;
        let here = player.character.position;
        let world = game.scene.world.as_ref()?;
        let mut best: Option<(f32, Candidate)> = None;
        for (i, v) in game.scene.vehicles.iter().enumerate() {
            if v.wrecked {
                continue;
            }
            let Some((template, entrances)) = by_model.get(&v.spec.model) else {
                continue;
            };
            let Some(crew) = driver(&v.crew).or_else(|| self.crew.clone()) else {
                continue;
            };
            let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id)) else {
                continue;
            };
            for e in entrances {
                let local = e
                    .point
                    .and_then(|p| {
                        point(
                            &mut self.points,
                            game.scene.source.as_mut(),
                            v.spec.model,
                            p,
                        )
                    })
                    .map(|(at, _)| at)
                    .or(v.spec.door)
                    .unwrap_or(Vec3::ZERO);
                let spot = at.transform_point3(local);
                let entrance_at = e.hardpoint.and_then(|h| {
                    let source = game.scene.source.as_mut();
                    point(&mut self.points, source, v.spec.model, h)
                });
                // In reach of the hull; of its entrances, the nearest.
                let mine = at.inverse().transform_point3(here);
                let (lo, hi) = v.spec.bounds;
                let hull = (mine.clamp(lo, hi) - mine).truncate_y().length();
                let d = (spot - here).truncate_y().length();
                if hull <= e.radius + SLACK && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((
                        d,
                        Candidate {
                            vehicle: i,
                            template: template.clone(),
                            entrance: *e,
                            crew: crew.clone(),
                            at: spot,
                            entrance_at,
                        },
                    ));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Starts the hijack in reach: the vehicle and its crewman join the
    /// scripts' world where they are, and the entrance's script starts.
    fn begin(&mut self, game: &mut Game) {
        let (State::Ready(l), Some(c)) = (&mut self.state, self.near.clone()) else {
            return;
        };
        let Some(player) = &game.scene.player else {
            return;
        };
        let m = &mut l.mission;
        m.put_player(player.character.position.to_array());
        let Some(hero) = m.world().borrow().player else {
            return;
        };
        let world = game.scene.world.as_ref();
        let v = &game.scene.vehicles[c.vehicle];
        let Some(at) = world.and_then(|w| w.physics.vehicle_transform(v.id?)) else {
            return;
        };
        let origin = at.transform_point3(Vec3::ZERO);
        let forward = at.transform_vector3(Vec3::Z);
        let yaw = forward.x.atan2(forward.z);
        let (Some(vehicle), Some(crewman)) = (
            m.spawn(&c.template, origin.to_array()),
            m.spawn(&c.crew, origin.to_array()),
        ) else {
            eprintln!("hijack: could not spawn {} or {}", c.template, c.crew);
            return;
        };
        m.place(vehicle, origin.to_array(), yaw);
        // Every node of its model is a hardpoint the scripts may ask
        // for (the hatch the blast goes off at, `hp_seat_lt`).
        let model = v.spec.model;
        if let Some(source) = game.scene.source.as_mut() {
            for (name, local) in nodes(source, model) {
                m.set_hardpoint(vehicle, name, at.transform_point3(local).to_array());
            }
        }
        if let Some(p) = c.entrance.point {
            m.set_hardpoint(vehicle, p, c.at.to_array());
        }
        if m.start_hijack(hero, crewman, vehicle, c.entrance.script) {
            eprintln!("hijack: {} started", c.template);
            eprintln!(
                "hijack: hull {:.2?}, turret box {:.2?}",
                v.spec.hull, v.spec.turret_box
            );
            game.input_locked = true;
            self.lag = 0.0;
            let pistol_parent = game
                .scene
                .source
                .as_mut()
                .and_then(|source| parent_to_model(source, model, PISTOL));
            let vehicle_nodes = game
                .scene
                .source
                .as_mut()
                .and_then(|source| vehicle_nodes(source, model));
            // The crewman's struggle at the hatch, by the driver's seat.
            let set = l.clips.sets.get(&c.template.to_ascii_lowercase()).copied();
            // Only a loop of the vehicle's own: the M113 and the bank truck
            // have none, and the tables fall back on a standing idle.
            let driver = Some(m2_assets::name_hash("seat_driver"));
            let crew_idle = set.and_then(|s| l.clips.seated(s, driver));
            let crew_loop = set
                .and_then(|s| seat_action_clip(&l.clips, driver, s, "ActionHijackHijackeeBLoopA"))
                .filter(|&c| Some(c) != crew_idle);
            eprintln!(
                "hijack: entrance {:08x} hardpoint {:08x?} at {:.2?}, door {:08x?} at {:.2?}, driver's seat {:.2?}, the crewman's own loop {crew_loop:08x?}, seated clip {crew_idle:08x?}",
                c.entrance.entrance,
                c.entrance.hardpoint,
                c.entrance_at,
                c.entrance.point,
                at.inverse().transform_point3(c.at),
                v.spec.seat,
            );
            self.active = Some(Active {
                pistol_parent,
                vehicle_guid: vehicle,
                crewman,
                crew: c.crew.clone(),
                hijackee: None,
                pending: None,
                roof: None,
                hatch: None,
                crew_loop,
                crew_idle,
                crew_first: None,
                crew_clips: 0,
                hatch_sought: false,
                entrance_at: c.entrance_at,
                crew_offset: None,
                lift_known: None,
                grips: Vec::new(),
                vehicle_nodes,
                vehicle_started: 0.0,
                vehicle_clip: None,
                lift: None,
                first: None,
                shown: None,
                vehicle: c.vehicle,
                hero,
                set,
                actions: Vec::new(),
                held: Vec::new(),
                clip: None,
                aborted: false,
                camera: Default::default(),
            });
            // Her clips move her from here on (`down` keeps her own
            // moves and gaits from playing over them, and what she did on
            // foot stops: her weapon's pose would lie over the clips).
            if let Some(p) = &mut game.scene.player {
                p.down = true;
                p.off_foot();
            }
        } else {
            eprintln!("hijack: {}'s script did not start", c.template);
        }
        for line in m.take_log() {
            eprintln!("hijack: {line}");
        }
        let commands = m.take_commands();
        if !follow(
            &mut self.active,
            &mut self.scripts_shown,
            &l.clips,
            m,
            commands,
            game,
        ) {
            self.active = None;
            game.input_locked = false;
        }
    }
}

/// The pad buttons (as the scripts number them, [`PAD`]) pressed since
/// the last time, and those held now.
pub fn pad_buttons(input: &mut Input) -> (Vec<u32>, Vec<u32>) {
    let pressed = PAD
        .iter()
        .filter(|(a, _)| input.take_pressed(*a))
        .map(|p| p.1)
        .collect();
    let held = PAD
        .iter()
        .filter(|(a, _)| input.held(*a))
        .map(|p| p.1)
        .collect();
    (pressed, held)
}

/// The pad as a player who answers every prompt at once would work it
/// (`--hijack-crew` with `--screenshot --drive`): presses the button a
/// press asks for, holds a hold's, taps (or alternates) nine times a
/// second. For testing.
#[derive(Default)]
pub struct Autopad {
    answered: Vec<(String, u32)>,
    tapped: f32,
    last: Option<u32>,
}

impl Autopad {
    /// Works `input` for the prompts up, `now` seconds in.
    pub fn answer(&mut self, prompts: &[Minigame], input: &mut Input, now: f32) {
        let action = |b: u32| PAD.iter().find(|p| p.1 == b).map(|p| p.0);
        // Let go of every key but a hold's.
        for (a, b) in PAD {
            let holding = prompts
                .iter()
                .any(|g| g.mode == "hold" && g.buttons.first() == Some(&b));
            if input.held(a) && !holding {
                input.button(a, false);
            }
        }
        let tap = now - self.tapped >= 1.0 / 9.0;
        for g in prompts {
            let first = g.buttons.first().copied().unwrap_or(0);
            let key = (g.mode.clone(), first);
            let fresh = !self.answered.contains(&key);
            if fresh {
                eprintln!(
                    "hijack: t={now:.1} prompt {} {:?} {:.2}s left",
                    g.mode, g.buttons, g.left
                );
                self.answered.push(key);
            }
            let button = match g.mode.as_str() {
                "press" if fresh => Some(first),
                "tap" if tap => Some(first),
                "alternate" if tap => {
                    let b = match (self.last, g.buttons.as_slice()) {
                        (Some(l), [a, b]) if l == *a => *b,
                        (_, [a, ..]) => *a,
                        _ => first,
                    };
                    self.last = Some(b);
                    Some(b)
                }
                "hold" if fresh => Some(first),
                _ => None,
            };
            if let Some(a) = button.and_then(action) {
                if g.mode != "press" {
                    self.tapped = now;
                }
                input.button(a, true);
            }
        }
        let open: Vec<(String, u32)> = prompts
            .iter()
            .map(|g| (g.mode.clone(), g.buttons.first().copied().unwrap_or(0)))
            .collect();
        self.answered.retain(|k| open.contains(k));
    }
}

impl Hijacks {
    /// Runs after the game's tick: while her hijack clip plays, she is
    /// where it carries her. Inferred: the people's hijack clips are cut
    /// in the vehicle's space (they start from its origin, facing its
    /// way), as the vehicle's own are. Then the camera is put on her
    /// ([`crate::hijack_camera`]), with a clip or without.
    pub fn place(&mut self, game: &mut Game, dt: f32) {
        self.carry(game);
        let scene = &mut game.scene;
        let (Some(world), Some(p)) = (&scene.world, &mut scene.player) else {
            return;
        };
        let (log, active) = (game.hijack_camera_log, self.active.as_mut());
        if let Some(line) = film(log, active, &world.physics, p, &scene.vehicles, dt) {
            eprintln!("{line}");
        }
    }

    /// Her place, and the vehicle's parts, as their clips have them now.
    fn carry(&self, game: &mut Game) {
        let Some(a) = &self.active else { return };
        // The vehicle's hijack clip moves its own parts (the hatch).
        if let (State::Ready(l), Some(clip), Some(nodes)) =
            (&self.state, &a.vehicle_clip, &a.vehicle_nodes)
            && let Some(v) = game.scene.vehicles.get_mut(a.vehicle)
        {
            let t = (l.mission.now() - a.vehicle_started) as f32;
            v.hijack_nodes = clip_nodes(nodes, clip, t);
        }
        let scene = &mut game.scene;
        let (Some(world), Some(p)) = (&scene.world, &mut scene.player) else {
            return;
        };
        let Some(clip) = a.clip else { return };
        let Some(at) = scene.vehicles[a.vehicle]
            .id
            .and_then(|id| world.physics.vehicle_transform(id))
        else {
            return;
        };
        let Some((_, rig)) = &p.model else { return };
        let Some(c) = rig.clips.get(clip) else { return };
        let t = rig
            .animator
            .current()
            .filter(|cur| cur.0 == clip)
            .map_or(0.0, |cur| cur.1)
            .min(c.info.duration);
        let pose = c.sample(&rig.skeleton, t);
        let Some(root) = pose.0.get(rig.skeleton.root()).map(|l| l.translation) else {
            return;
        };
        let forward = rig
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let model_yaw = forward.x.atan2(forward.y);
        let ahead = at.transform_vector3(Vec3::Z);
        let yaw = ahead.x.atan2(ahead.z);
        // Her clips play in the driver's seat's place (the scripts set her
        // `InVehicle`, the stance whose clips sit at the seat): one place
        // for the whole hijack, the clips' roots running on from one to
        // the next. Without the seat's point, the vehicle's origin with
        // the lift fitted to the hatch's roof, the first clip on the
        // ground (the old way).
        let seat = scene.vehicles[a.vehicle].spec.seat;
        let lift = a.lift.filter(|_| a.clip != a.first);
        let origin = at.transform_point3(her_origin(seat, lift));
        let off = m2_math::glam::Quat::from_rotation_y(yaw)
            * Vec3::new(root.x - c.info.pin.x, 0.0, root.z - c.info.pin.y);
        p.facing = yaw + model_yaw;
        p.character.position = origin + off;
        p.character.velocity = Vec3::ZERO;
    }

    /// Seats the riders of the vehicles near her ([`Rider`]) in the
    /// scene's [`riders`](crate::scene::Scene::riders): every rider of
    /// every vehicle within [`RIDER_DISTANCE`] that isn't wrecked, but the
    /// driver of what she drives and the vehicle a hijack plays on (its
    /// crewman is out on foot). Their kinds load as people's do; until
    /// then they aren't drawn.
    /// Clip `hash` bound to the skeleton of people kind `kind`, loaded
    /// once ([`Hijacks::rider_clips`]).
    fn rider_bind(
        &mut self,
        game: &mut Game,
        hash: u32,
        kind: usize,
    ) -> Option<m2_engine::BoundClip> {
        if let std::collections::hash_map::Entry::Vacant(e) = self.rider_clips.entry(hash) {
            e.insert(load(game, hash));
        }
        let k = &game.scene.people.kinds[kind];
        self.rider_clips[&hash]
            .clone()
            .and_then(|c| bind_rider(hash, c, &k.rig.skeleton, &k.role))
    }

    /// A rider's rig's clips on `seat`: the seated clip `bound`, then,
    /// on a seat idle seat whose five clips all bind, those
    /// ([`Rider::seat_idle`]).
    fn rider_rig_clips(
        &mut self,
        game: &mut Game,
        seat: &Seat,
        kind: usize,
        bound: m2_engine::BoundClip,
    ) -> Vec<m2_engine::BoundClip> {
        let mut clips = vec![bound];
        if let Some(a) = seat.aims {
            let more: Option<Vec<_>> = a
                .aims
                .iter()
                .chain(&a.steps)
                .map(|&h| self.rider_bind(game, h, kind))
                .collect();
            if let Some(more) = more {
                clips.extend(more);
                for h in a.layers.into_iter().flatten() {
                    if let Some(c) = self.rider_bind(game, h, kind) {
                        clips.push(c);
                    }
                }
            }
        }
        clips
    }

    /// The rider in seat `seat` of vehicle `i` is killed there: their gun
    /// falls ([`crate::scene::Scene::seat_deaths`]) and they die as the
    /// seat's `SeatDieAction` says ([`m2_engine::seats::DieAction`]).
    /// Ours: the seat counts as empty from here on, where the 360's rider
    /// holds it until they are out of it.
    fn rider_dies(&mut self, game: &mut Game, i: usize, seat: u32) {
        let Some(v) = game.scene.vehicles.get_mut(i) else {
            return;
        };
        let who = v
            .crew
            .iter()
            .find(|(s, _)| seat_hash(s) == seat)
            .map(|c| c.1.clone());
        v.crew.retain(|(s, _)| seat_hash(s) != seat);
        let action = v
            .spec
            .seating
            .as_ref()
            .and_then(|s| Some(s.seats[s.seat(seat)?].die_action))
            .unwrap_or_default();
        let hull = v.spec.hull;
        let carry = v.spec.seat_carry(seat, v.turret, &v.aims);
        let key = (v.spec.model, v.spec.label.to_ascii_lowercase(), seat);
        let at =
            v.id.zip(game.scene.world.as_ref())
                .and_then(|(id, w)| Some((w.physics.vehicle_transform(id)?, &w.physics)));
        let placed = game
            .scene
            .riders
            .iter()
            .position(|r| r.prop.is_none() && r.vehicle == i && r.seat == seat);
        let (Some(who), Some((at, physics)), Some(p)) = (who, at, placed) else {
            eprintln!(
                "rider: vehicle {i}'s {seat:08x} rider is killed, not in play: the seat empties"
            );
            return;
        };
        let mut r = game.scene.riders.remove(p);
        let from = r.frame.transform_point3(Vec3::ZERO);
        let lies = gun_lands(physics, at, hull, from);
        game.scene.seat_deaths.push((lies, who.clone(), true));
        // Where his clips' origin is now, a gunner's turned with his gun.
        let playing = r.rig.animator.current().map_or(0, |c| c.0);
        let (_, turn, place) = ((at * carry).inverse()
            * r.frame
            * Mat4::from_translation(-seat_offset(&r.rig, playing)))
        .to_scale_rotation_translation();
        let clip = action.plays().and_then(|a| {
            let State::Ready(loaded) = &self.state else {
                return None;
            };
            let set = self.rider_seats.get(&key).copied().flatten()?.set;
            seat_action_clip(&loaded.clips, Some(seat), set, a)
        });
        let bound = clip.and_then(|c| self.rider_bind(game, c, r.kind));
        let (mut index, mut left) = (playing, 0.0);
        if let (Some(b), Some(a)) = (bound, action.plays()) {
            left = b.info.duration;
            let mut clips = r.rig.clips.to_vec();
            index = clips.len();
            clips.push(b);
            r.rig.clips = std::sync::Arc::new(clips);
            r.rig.seat_blend = None;
            r.rig
                .animator
                .play_action(index, true, m2_assets::name_hash(a));
        }
        eprintln!(
            "rider: vehicle {i}'s {seat:08x} rider, a {who}, is killed: {action:?}, clip {clip:08x?} \
             of {left:.2} s"
        );
        game.scene.dying_riders.push(DyingRider {
            rider: r,
            who,
            action,
            clip: index,
            left,
            at: place,
            turn,
        });
    }

    /// Plays the deaths of those killed in their seats, and when one is
    /// over leaves their body where the seat's action leaves one: limp
    /// from the pose they died in. A vehicle wrecked or gone ends it early
    /// (inferred).
    fn step_dying(&mut self, game: &mut Game, dt: f32) {
        for mut d in std::mem::take(&mut game.scene.dying_riders) {
            let now = game
                .scene
                .vehicles
                .get(d.rider.vehicle)
                .filter(|v| !v.wrecked)
                .zip(game.scene.world.as_ref())
                .and_then(|(v, w)| {
                    let id = v.id?;
                    let carry = v.spec.seat_carry(d.rider.seat, v.turret, &v.aims);
                    let at = w.physics.vehicle_transform(id)?;
                    Some((at * carry, w.physics.vehicle_velocity(id)))
                });
            if let (Some((at, _)), Some(left)) = (now, death_left(d.left, dt)) {
                d.left = left;
                d.rider.rig.advance(dt);
                d.rider.frame = at * seat_frame(d.at, d.turn, seat_offset(&d.rider.rig, d.clip));
                game.scene.dying_riders.push(d);
                continue;
            }
            let body = d.action.leaves_body()
                && body_falls(game, &d.who, &d.rider, now.map_or(Vec3::ZERO, |n| n.1));
            eprintln!(
                "rider: the {} killed in vehicle {}'s {:08x} is out of the seat: {}",
                d.who,
                d.rider.vehicle,
                d.rider.seat,
                if body { "their body falls" } else { "gone" }
            );
        }
    }

    fn seat_riders(&mut self, game: &mut Game, dt: f32) {
        // Riders her rounds killed die in their seats
        // ([`crate::combat::Combat::round_into_riders`]).
        for (i, seat) in std::mem::take(&mut game.combat.rider_kills) {
            self.rider_dies(game, i, seat);
        }
        self.step_dying(game, dt);
        let mut riders = std::mem::take(&mut game.scene.riders);
        let mut tally = RiderTally::default();
        let here = game.focus();
        let hers = game.scene.player.as_ref().and_then(|p| p.driving);
        let busy = self.active.as_ref().map(|a| a.vehicle);
        let driver_seat = m2_assets::name_hash("seat_driver");
        let mut wanted: Vec<(usize, u32, String)> = Vec::new();
        if let Some(world) = game.scene.world.as_ref() {
            for (i, v) in game.scene.vehicles.iter().enumerate() {
                if v.wrecked || v.crew.is_empty() || Some(i) == busy {
                    continue;
                }
                let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id)) else {
                    continue;
                };
                if at.transform_point3(Vec3::ZERO).distance(here) > RIDER_DISTANCE {
                    continue;
                }
                for (seat, who) in &v.crew {
                    let hash = seat_hash(seat);
                    if Some(i) == hers && hash == driver_seat {
                        continue;
                    }
                    wanted.push((i, hash, who.clone()));
                }
            }
        }
        riders.retain(|r| {
            r.prop.is_some() || wanted.iter().any(|w| w.0 == r.vehicle && w.1 == r.seat)
        });
        for (i, hash, who) in wanted {
            tally.seats += 1;
            let v = &game.scene.vehicles[i];
            let vehicle_model = v.spec.model;
            let key = (vehicle_model, v.spec.label.to_ascii_lowercase(), hash);
            if !self.rider_seats.contains_key(&key) {
                let State::Ready(loaded) = &self.state else {
                    return;
                };
                let seat = find_seat(game, &mut self.points, &loaded.clips, i, Some(hash));
                eprintln!(
                    "rider: model {:08x} ({}) seat {hash:08x}: {seat:?}",
                    key.0, key.1
                );
                self.rider_seats.insert(key.clone(), seat);
            }
            let Some(seat) = self.rider_seats[&key] else {
                tally.no_seat += 1;
                continue;
            };
            let model = game.scene.world.as_ref().and_then(|w| {
                let db = &w.index.template_db;
                db.get(&who).and_then(|t| t.model)
            });
            // Asked for though they aren't seen: their body lies outside
            // once the vehicle is destroyed ([`crate::game`]).
            let kind = game.scene.people.rider_kind(&who, model);
            if !seat.shown {
                tally.hidden += 1;
                continue;
            }
            let Some(kind) = kind else {
                tally.no_kind += 1;
                continue;
            };
            let place = riders.iter().position(|r| {
                r.prop.is_none() && r.vehicle == i && r.seat == hash && r.kind == kind
            });
            let index = match place {
                Some(p) => p,
                None => {
                    if let std::collections::hash_map::Entry::Vacant(e) =
                        self.rider_clips.entry(seat.clip)
                    {
                        e.insert(load(game, seat.clip));
                    }
                    let k = &game.scene.people.kinds[kind];
                    // A clip that won't bind to a kind's skeleton is tried
                    // once, not cloned and bound again every tick.
                    if self.rider_unbound.contains(&(seat.clip, kind)) {
                        tally.no_clip += 1;
                        continue;
                    }
                    let Some(bound) = self.rider_clips[&seat.clip]
                        .clone()
                        .and_then(|c| bind_rider(seat.clip, c, &k.rig.skeleton, &k.role))
                    else {
                        self.rider_unbound.insert((seat.clip, kind));
                        tally.no_clip += 1;
                        continue;
                    };
                    let clips = self.rider_rig_clips(game, &seat, kind, bound);
                    let k = &game.scene.people.kinds[kind];
                    let mut rig = crate::scene::Rig {
                        clips: std::sync::Arc::new(clips),
                        locomotion: None,
                        animator: Default::default(),
                        cues: Vec::new(),
                        aim: None,
                        two_handed: false,
                        ..k.rig.clone()
                    };
                    rig.animator.play(0);
                    let look = (i, vehicle_model, hash);
                    let outfit = match self.rider_looks.get(&look) {
                        Some(o) => o.clone(),
                        None => {
                            let o = game.scene.people.dress_as(kind, &who);
                            self.rider_looks.insert(look, o.clone());
                            o
                        }
                    };
                    riders.retain(|r| !(r.prop.is_none() && r.vehicle == i && r.seat == hash));
                    riders.push(Rider {
                        vehicle: i,
                        prop: None,
                        guid: None,
                        seat: hash,
                        kind,
                        rig,
                        outfit,
                        frame: Mat4::IDENTITY,
                        body: m2_engine::weapons::SeatedBody::READ,
                        seat_idle: Some(Default::default()),
                    });
                    riders.len() - 1
                }
            };
            let Some(at) = game
                .scene
                .world
                .as_ref()
                .zip(game.scene.vehicles[i].id)
                .and_then(|(w, id)| w.physics.vehicle_transform(id))
            else {
                continue;
            };
            let v = &game.scene.vehicles[i];
            let aim = v.spec.aimer_of_seat(hash).and_then(|k| {
                Some((
                    v.spec.aimers[k].yaw_pivot?,
                    v.aims.get(k).copied().unwrap_or_default(),
                ))
            });
            let carry = v.spec.seat_carry(hash, v.turret, &v.aims);
            let r = &mut riders[index];
            r.frame = at * carry * rider_place(&mut r.rig, r.seat_idle.as_mut(), seat, aim, dt);
            r.body = seated_body(&r.rig);
            tally.drawn += 1;
        }
        // A vehicle gone (or its index reused) takes its riders' looks.
        let vehicles = &game.scene.vehicles;
        self.rider_looks
            .retain(|&(i, model, _), _| vehicles.get(i).is_some_and(|v| v.spec.model == model));
        // Where the riders sit, for her rounds, each keeping the health
        // left to them (their template's `Health` when first seated).
        let mut spots = Vec::new();
        for r in riders.iter().filter(|r| r.prop.is_none()) {
            let hp = game
                .combat
                .rider_spots
                .iter()
                .find(|s| s.vehicle == r.vehicle && s.seat == r.seat)
                .map(|s| s.hp)
                .unwrap_or_else(|| {
                    let who = game.scene.vehicles.get(r.vehicle).and_then(|v| {
                        v.crew
                            .iter()
                            .find(|(s, _)| seat_hash(s) == r.seat)
                            .map(|c| c.1.clone())
                    });
                    game.scene
                        .world
                        .as_ref()
                        .and_then(|w| {
                            let db = &w.index.template_db;
                            db.ai.get(&db.id(&who?)?).map(|a| a.health)
                        })
                        .unwrap_or(m2_engine::AiProfile::default().health)
                });
            // Their seat keeps their body in the world
            // (`bIsRiderVulnerable`): her rounds meet them there.
            let exposed = game
                .scene
                .vehicles
                .get(r.vehicle)
                .and_then(|v| v.spec.seating.as_ref())
                .and_then(|seats| Some(seats.seats[seats.seat(r.seat)?].flags.rider_vulnerable))
                .unwrap_or(false);
            spots.push(crate::combat::RiderSpot {
                vehicle: r.vehicle,
                prop: None,
                seat: r.seat,
                frame: r.frame,
                body: r.body,
                hp,
                exposed,
            });
        }
        // Those on props are [`seat_prop_riders`](Self::seat_prop_riders)'s.
        spots.extend(
            game.combat
                .rider_spots
                .drain(..)
                .filter(|s| s.prop.is_some()),
        );
        game.combat.rider_spots = spots;
        game.scene.riders = riders;
        self.riders = tally;
        if tally.drawn != self.told_riders.drawn {
            eprintln!("riders: {tally:?}");
            self.told_riders = tally;
        }
    }

    /// Seats the riders of the layers' props near her
    /// ([`Scene::prop_crews`]) as [`Hijacks::seat_riders`] seats a
    /// vehicle's: on the seat the prop's template's `SeatLink` names, at
    /// its hardpoint on the prop's model, playing the tables' `InVehicle`
    /// `Idle` clip for the template's `VehicleAnimationSet`.
    ///
    /// From samples: the PMC HQ's interior (`HqInterior`, template
    /// `pmchq_interior`) has one `Rider` record of its own, Fiona Taylor
    /// in seat a651ff78, and its template one `SeatLink` for that seat,
    /// hardpoint 7ce3f665; the three recruits' interior pieces
    /// (`_pmcoutpost_interior_recruitheli`, `..mechanic`, `..jet`) each
    /// carry their recruit the same way. The scripts find a starter as the
    /// prop's first rider (`WifPmcInterior._EnableStarter`), and offer
    /// her `Talk` by where she is: where she sits goes back to them
    /// ([`Scene::prop_rider_spots`]).
    ///
    /// A gunner on an emplaced gun is there to be hit
    /// ([`crate::combat::RiderSpot::prop`]) and keeps the gun from her
    /// ([`crate::placed::Placed::keep_taken`]); killed, his body falls there and
    /// the seat empties. From the 360 code: a rider's body stays in the
    /// world in a `bIsRiderVulnerable` seat (0x822A0958). Inferred: every
    /// emplaced gun's seat is one (the flag it has is logged). Not ported:
    /// he neither turns nor fires the gun.
    ///
    /// [`Scene::prop_crews`]: crate::scene::Scene::prop_crews
    /// [`Scene::prop_rider_spots`]: crate::scene::Scene::prop_rider_spots
    fn seat_prop_riders(&mut self, game: &mut Game, dt: f32) {
        if !matches!(self.state, State::Ready(_)) {
            return;
        }
        let here = game.focus();
        let mut riders = std::mem::take(&mut game.scene.riders);
        // Gunners killed: their bodies fall where they sat, and the scripts
        // hear of it. Until those have them dead they are kept from their
        // seats here.
        for (rider, hers) in std::mem::take(&mut game.combat.gunner_kills) {
            if let Some(i) = riders.iter().position(|r| r.guid == Some(rider)) {
                let r = riders.remove(i);
                self.gunner_falls(game, rider, &r);
            }
            game.scene.gunners_killed.push((rider, hers));
            self.dead_gunners.insert(rider);
        }
        let crews = &game.scene.prop_crews;
        self.dead_gunners
            .retain(|d| crews.iter().any(|(_, crew)| crew.iter().any(|c| c.1 == *d)));
        let hers = game.combat.manned.as_ref().map(|m| m.entity);
        let mut wanted: Vec<(u32, u32, u32, String, Mat4, u32)> = Vec::new();
        for (g, crew) in &game.scene.prop_crews {
            // She has it already (its gunner's model came in late).
            if hers == Some(*g) {
                continue;
            }
            let Some((p, _)) = game.scene.props.get(*g) else {
                continue;
            };
            if p.wrecked || p.position.distance(here) > RIDER_DISTANCE {
                continue;
            }
            let at = Mat4::from_rotation_translation(p.rotation, p.position);
            for (seat, rider, who) in crew {
                if self.dead_gunners.contains(rider) {
                    continue;
                }
                wanted.push((*g, *rider, seat_hash(seat), who.clone(), at, p.model));
            }
        }
        riders.retain(|r| {
            r.prop.is_none() || wanted.iter().any(|w| Some(w.0) == r.prop && w.2 == r.seat)
        });
        let mut spots = Vec::new();
        let before = std::mem::take(&mut game.combat.rider_spots);
        let (before, vehicles): (Vec<_>, Vec<_>) =
            before.into_iter().partition(|s| s.prop.is_some());
        game.combat.rider_spots = vehicles;
        for (g, rider, hash, who, at, model) in wanted {
            let template = game.scene.props.get(g).map_or(0, |(p, _)| p.template);
            // An emplaced gun's gunner: his health to start, and whether his
            // seat is `bIsRiderVulnerable`.
            let gunner = game.scene.world.as_ref().and_then(|w| {
                let db = &w.index.template_db;
                let seats = db.vehicle_seats.get(&template);
                let flag = seats.and_then(|s| Some(s.seats[s.seat(hash)?].flags.rider_vulnerable));
                let health = db.id(&who).and_then(|id| db.ai.get(&id));
                let health = health.map_or(m2_engine::AiProfile::default().health, |a| a.health);
                db.emplaced(template).then_some((health, flag))
            });
            let key = (model, template, hash);
            if !self.prop_seats.contains_key(&key) {
                let State::Ready(loaded) = &self.state else {
                    return;
                };
                let seat =
                    find_prop_seat(game, &mut self.points, &loaded.clips, model, template, hash);
                eprintln!("rider: prop {g:#x} model {model:08x} seat {hash:08x}: {seat:?}");
                self.prop_seats.insert(key, seat);
            }
            let Some(seat) = self.prop_seats[&key] else {
                continue;
            };
            let model_of = game
                .scene
                .world
                .as_ref()
                .and_then(|w| w.index.template_db.get(&who).and_then(|t| t.model));
            let Some(kind) = game.scene.people.rider_kind(&who, model_of) else {
                continue;
            };
            let index = match riders
                .iter()
                .position(|r| r.prop == Some(g) && r.seat == hash && r.kind == kind)
            {
                Some(i) => i,
                None => {
                    if let std::collections::hash_map::Entry::Vacant(e) =
                        self.rider_clips.entry(seat.clip)
                    {
                        e.insert(load(game, seat.clip));
                    }
                    if self.rider_unbound.contains(&(seat.clip, kind)) {
                        continue;
                    }
                    let k = &game.scene.people.kinds[kind];
                    let Some(bound) = self.rider_clips[&seat.clip]
                        .clone()
                        .and_then(|c| bind_rider(seat.clip, c, &k.rig.skeleton, &k.role))
                    else {
                        self.rider_unbound.insert((seat.clip, kind));
                        continue;
                    };
                    let clips = self.rider_rig_clips(game, &seat, kind, bound);
                    let k = &game.scene.people.kinds[kind];
                    let mut rig = crate::scene::Rig {
                        clips: std::sync::Arc::new(clips),
                        locomotion: None,
                        animator: Default::default(),
                        cues: Vec::new(),
                        aim: None,
                        two_handed: false,
                        ..k.rig.clone()
                    };
                    rig.animator.play(0);
                    let outfit = match self.prop_looks.get(&rider) {
                        Some(o) => o.clone(),
                        None => {
                            let o = game.scene.people.dress_as(kind, &who);
                            self.prop_looks.insert(rider, o.clone());
                            o
                        }
                    };
                    eprintln!(
                        "rider: {who} ({rider:#x}) sits on prop {g:#x}, clip {:08x}{}",
                        seat.clip,
                        gunner.map_or(String::new(), |(health, flag)| format!(
                            ", its gunner: {health} health, bIsRiderVulnerable {flag:?}"
                        ))
                    );
                    riders.retain(|r| !(r.prop == Some(g) && r.seat == hash));
                    riders.push(Rider {
                        vehicle: usize::MAX,
                        prop: Some(g),
                        guid: Some(rider),
                        seat: hash,
                        kind,
                        rig,
                        outfit,
                        frame: Mat4::IDENTITY,
                        body: m2_engine::weapons::SeatedBody::READ,
                        seat_idle: Some(Default::default()),
                    });
                    riders.len() - 1
                }
            };
            let r = &mut riders[index];
            // Just sat down (its frame not set yet).
            let fresh = r.frame == Mat4::IDENTITY;
            r.frame = at * rider_place(&mut r.rig, r.seat_idle.as_mut(), seat, None, dt);
            if fresh {
                log_prop_rider(game, model, &r.rig, at.inverse() * r.frame, seat, &who);
            }
            let ahead = r.frame.transform_vector3(Vec3::Z);
            spots.push((
                rider,
                r.frame.transform_point3(Vec3::ZERO),
                ahead.x.atan2(ahead.z),
            ));
            if let Some((health, _)) = gunner {
                r.body = seated_body(&r.rig);
                game.combat.rider_spots.push(crate::combat::RiderSpot {
                    vehicle: usize::MAX,
                    prop: Some((g, rider)),
                    seat: hash,
                    frame: r.frame,
                    body: r.body,
                    hp: health_left(&before, rider).unwrap_or(health),
                    exposed: true,
                });
            }
        }
        game.scene.riders = riders;
        game.scene.prop_rider_spots = spots;
    }

    /// The body of gunner `rider` (drawn as `r`), killed on his emplaced
    /// gun, goes down where he sat.
    fn gunner_falls(&self, game: &mut Game, rider: u32, r: &Rider) {
        let who = game
            .scene
            .prop_crews
            .iter()
            .flat_map(|(_, crew)| crew)
            .find(|c| c.1 == rider)
            .map(|c| c.2.clone());
        let at = r.frame.transform_point3(Vec3::ZERO);
        // His gun falls like any soldier's. From the 360's data: every
        // emplaced gun's seat is `SeatDieAction` 2, out at once and limp.
        let fell = who.as_ref().is_some_and(|who| {
            game.scene.seat_deaths.push((
                at - r.frame.transform_vector3(Vec3::Z) * GUN_CLEAR,
                who.clone(),
                true,
            ));
            body_falls(game, who, r, Vec3::ZERO)
        });
        eprintln!(
            "rider: {} ({rider:#x}), gunner of emplaced gun {:#x}, is killed at {at:.1}; the gun \
             is free (body {fell})",
            who.as_deref().unwrap_or("?"),
            r.prop.unwrap_or(0)
        );
    }

    /// Forgets the parts set, doors and riders' looks of the vehicles whose
    /// slot another has taken: the new one is dressed for itself, its doors
    /// as it was made.
    fn forget_reused(&mut self, scene: &mut crate::scene::Scene) {
        let mut forgotten = Vec::new();
        for i in scene.reused_since(&mut self.reused_seen) {
            self.dressed.retain(|d| d.0 != i);
            self.doors.retain(|d, _| d.0 != i);
            self.rider_looks.retain(|l, _| l.0 != i);
            forgotten.push(i);
            self.told_bike = self.told_bike.filter(|&b| b != i);
        }
        scene
            .dying_riders
            .retain(|d| !forgotten.contains(&d.rider.vehicle));
    }

    /// While she drives (and no hijack plays), she sits in the driver's
    /// seat, playing the clip the tables give that seat, turned and
    /// tilted with the vehicle. Runs after the game's tick, like
    /// [`place`](Self::place).
    pub fn seat(&mut self, game: &mut Game, dt: f32) {
        self.forget_reused(&mut game.scene);
        let State::Ready(loaded) = &self.state else {
            return;
        };
        dress(game, &mut self.dressed, &loaded.clips);
        self.seat_riders(game, dt);
        self.seat_prop_riders(game, dt);
        self.scripted_doors(game);
        self.swing_doors(game, dt);
        let State::Ready(loaded) = &self.state else {
            return;
        };
        // Her seat idle blend holds only while she mans a gun's seat
        // ([`Hijacks::seat_manned`] sets it again each frame).
        if let Some((_, rig)) = game.scene.player.as_mut().and_then(|p| p.model.as_mut()) {
            rig.seat_blend = None;
        }
        if let Some(a) = &mut self.active {
            draw_hijackee(a, game, dt);
            return;
        }
        let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
            self.told_bike = None;
            let manned = self.seat_manned(game, dt);
            if !manned {
                self.manned_idle = None;
            }
            let manning = manned || self.seat_aboard(game, dt);
            if let Some(p) = &mut game.scene.player {
                p.manning = manning;
                if !manning {
                    p.seated = false;
                    p.seat_frame = None;
                }
            }
            return;
        };
        let Some(v) = game.scene.vehicles.get(i) else {
            return;
        };
        // By the template the seat comes from (its label names it): the
        // soft-top and gun M151s share a model, not their seats.
        let key = (v.spec.model, v.spec.label.to_ascii_lowercase());
        if !self.seats.contains_key(&key) {
            let seat = find_seat(game, &mut self.points, &loaded.clips, i, None);
            eprintln!("seat: model {:08x} ({}) {seat:?}", key.0, key.1);
            // Where the clip has her from its origin (pinned as a walk
            // is, her pelvis would go on the seat point).
            if let Some(index) = seat.and_then(|s| bind(game, s.clip))
                && let Some((_, rig)) = game.scene.player.as_ref().and_then(|p| p.model.as_ref())
            {
                let c = &rig.clips[index];
                eprintln!(
                    "seat: clip {:08x}: root starts at {:.2?} (x, z), pelvis {:.2} m up at {:.2?}",
                    c.hash,
                    c.info.root_start.to_array(),
                    c.info.hips,
                    (c.info.root_start - c.info.pin).to_array()
                );
            }
            self.seats.insert(key.clone(), seat);
        }
        // In another seat than the driver's (the use key put her in a
        // passenger's or gunner's), that seat's own link, hardpoint and
        // clip, as a rider's.
        let ride = game
            .ride
            .filter(|r| r.0 == i)
            .map(|r| r.1)
            .filter(|&s| s != m2_assets::name_hash("seat_driver"));
        let her_seat = match ride {
            Some(s) => {
                let k = (key.0, key.1.clone(), s);
                if !self.rider_seats.contains_key(&k) {
                    let seat = find_seat(game, &mut self.points, &loaded.clips, i, Some(s));
                    eprintln!("seat: she sits in {s:08x} of {}: {seat:?}", key.1);
                    self.rider_seats.insert(k.clone(), seat);
                }
                self.rider_seats[&k]
            }
            None => self.seats[&key],
        };
        // Getting in or out by the clips.
        if game.boarding.as_ref().is_some_and(|b| b.vehicle == i)
            && (crawl_step(game, dt) || self.board(game, i, dt))
        {
            return;
        }
        // What she did on foot stops (Player::update, which would end it,
        // doesn't run while she drives).
        if let Some(p) = &mut game.scene.player {
            p.off_foot();
        }
        // Inside, under a hatch, she isn't seen: as the hijack scripts
        // left her, else as the vehicle's entrance has it (a DriverHatch:
        // inside).
        let shown = |s: &Seat| self.scripts_shown.get(&key).copied().unwrap_or(s.shown);
        // At the wheel, the steering clip of her steer's band (from the
        // 360 code, 0x8229BC50), held while it lasts; straight, the Idle.
        let steering = ride.is_none() && !game.scene.vehicles[i].spec.is_helicopter();
        let band = steer_band(game.steer).filter(|_| steering);
        let steer_clip = |seat: &Seat| band.and_then(|b| seat.steer[b]);
        // How far through a sweeping seat's clip her hands are.
        let sweep = her_seat.and_then(|s| s.sweep).filter(|_| steering);
        let turn = sweep.and_then(|c| sweep_turn(&mut self.sweep_turns, game, c));
        let (spec, id) = (&game.scene.vehicles[i].spec, game.scene.vehicles[i].id);
        let ridden = (game.scene.world.as_ref())
            .zip(id)
            .map(|(w, id)| (&w.physics, id));
        let sweep_to = crate::bars::hands_at(spec, ridden, game.steer, turn);
        let banded = her_seat.map_or([None; 4], |s| s.steer);
        if !steering {
            self.told_bike = None;
        } else if spec.is_bike() && self.told_bike.replace(i) != Some(i) {
            eprintln!("{}", crate::bars::line(spec, sweep, turn, banded));
        }
        if let (Some(clip), Some((physics, id)), true) = (sweep, ridden, spec.is_bike())
            && self.bike_hands.due(physics, id, game.steer, dt)
        {
            let rig = (game.scene.player.as_ref()).and_then(|p| p.model.as_ref().map(|m| &m.1));
            let hands = rig.and_then(|r| {
                let clip = r.clips.iter().find(|c| c.hash == clip)?;
                crate::bars::hands_from_middle(&r.skeleton, clip, sweep_to)
            });
            let held = crate::bars::Held::now(spec, physics, id, game.steer, sweep_to, hands);
            eprintln!("{}", held.line());
        }
        // Killed seated: how long since, for her death clips.
        let down = game.scene.player.as_ref().is_some_and(|p| p.down);
        self.seated_dead = down.then(|| self.seated_dead.map_or(0.0, |t| t + dt));
        let dead_for = self.seated_dead;
        // In a gunner's seat of the seat idle (not the driver's): its
        // clips, and the turret her seat aims, as an AI gunner's
        // ([`rider_place`]).
        let gun = ride.and_then(|s| {
            let v = &game.scene.vehicles[i];
            let k = v.spec.aimer_of_seat(s)?;
            Some((
                v.spec.aimers[k].yaw_pivot?,
                v.aims.get(k).copied().unwrap_or_default(),
            ))
        });
        let idle_key = (key.0, i as u32, ride.unwrap_or(0));
        let firing = game.combat.fire_held;
        if self
            .manned_idle
            .as_ref()
            .is_some_and(|(k, _)| *k != idle_key)
            || ride.is_none()
        {
            self.manned_idle = None;
        }
        let seated = her_seat.filter(shown).and_then(|seat| {
            let idle = seat
                .aims
                .filter(|_| ride.is_some())
                .and_then(|a| bind_seat_idle(game, a));
            let swept = seat.sweep.filter(|_| steering).and_then(|c| bind(game, c));
            let steered = steer_clip(&seat).and_then(|c| bind(game, c));
            let death = dead_for.map(|_| seat.death.map(|c| c.and_then(|c| bind(game, c))));
            let index = bind(game, seat.clip)?;
            let scene = &mut game.scene;
            let world = scene.world.as_ref()?;
            let v = &scene.vehicles[i];
            // On the seat, carried by the turrets under it.
            let carry = ride.map_or(Mat4::IDENTITY, |s| v.spec.seat_carry(s, v.turret, &v.aims));
            let at = world.physics.vehicle_transform(v.id?)? * carry;
            let p = scene.player.as_mut()?;
            let (_, rig) = p.model.as_mut()?;
            // Dead in the seat: the seat's Die once, then its Dead (the
            // state table's InVehicle Die -> Complete -> Dead, ragdoll
            // NONE). With neither clip she sits on as before.
            let dying = death.zip(dead_for).and_then(|(clips, t)| {
                let die = clips[0].map(|c| rig.clips[c].info.duration);
                let (k, once) = seated_death(die, clips[1].is_some(), t)?;
                let clip = clips[k]?;
                rig.animator
                    .play_action(clip, once, m2_assets::name_hash(DEATH_ACTIONS[k]));
                Some(clip)
            });
            match (swept, band, steered) {
                _ if dying.is_some() => {}
                // Sweeping: the SteerSweep clip held at the steer's point
                // through it (0x8229BC50's sweep flag).
                (Some(s), ..) => {
                    rig.animator
                        .play_action(s, true, m2_assets::name_hash("SteerSweep"));
                    let length = rig.clips[s].info.duration;
                    rig.animator.seek(sweep_to * length);
                }
                (None, Some(b), Some(s)) => {
                    rig.animator
                        .play_action(s, true, m2_assets::name_hash(STEER_ACTIONS[b]))
                }
                _ => rig.animator.play_action(index, false, IDLE_ACTION),
            }
            let mut place = None;
            if let (None, Some(clips)) = (dying, idle) {
                let gun = gun.unwrap_or((seat.at, (0.0, 0.0)));
                let state = match &mut self.manned_idle {
                    Some((_, st)) => st,
                    slot => &mut slot.insert((idle_key, Default::default())).1,
                };
                place = Some(seat_idle_frame(rig, state, clips, seat, gun, firing, dt).0);
            } else {
                rig.animator.advance(dt);
            }
            let forward = rig
                .locomotion
                .as_ref()
                .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
            let ahead = at.transform_vector3(seat.turn * Vec3::Z);
            p.facing = ahead.x.atan2(ahead.z) + forward.x.atan2(forward.y);
            // Her clip's space is the seat's hardpoint's, its origin on
            // the seat, with the vehicle's whole turn.
            let frame = at
                * place.unwrap_or_else(|| {
                    let offset = seat_offset(rig, dying.unwrap_or(index));
                    seat_frame(seat.at, seat.turn, offset)
                });
            p.seat_frame = Some(frame);
            p.character.position = frame.transform_point3(Vec3::ZERO);
            p.character.velocity = Vec3::ZERO;
            Some(())
        });
        if let Some(p) = &mut game.scene.player {
            p.seated = seated.is_some();
            p.manning = false;
            if !p.seated {
                p.seat_frame = None;
            }
        }
    }

    /// Seats her on the emplaced gun she mans ([`crate::combat::Manned`])
    /// as an AI gunner is seated on one ([`find_prop_seat`]): her clip's
    /// origin on its seat's hardpoint (`SeatLink` `3a7f35d1`, the model's
    /// `1b8194a7`, level with the gun's feet), playing its animation
    /// set's `InVehicle` `Idle` clip, out of the physics' way. Whether
    /// she could be seated (else she stands behind it as before).
    ///
    /// From samples: the seat link, its hardpoint and the clip (the
    /// tables'), as for the AI gunners. Invented: she goes round with the
    /// turret, about its yaw bone (the seat's hardpoint is on the gun's
    /// standing body, so the model alone would leave her where it faced
    /// at rest while the gun turns up to 90 degrees away); the engine's
    /// own turret seat update is not decoded. Before, she was put at the
    /// seat's place at her own feet' height, inside the gun's collision,
    /// which stood her on top of it (playtest 11-13: some 0.6 m up).
    fn seat_manned(&mut self, game: &mut Game, dt: f32) -> bool {
        let State::Ready(loaded) = &self.state else {
            return false;
        };
        let Some(m) = game.combat.manned.as_ref() else {
            return false;
        };
        let Some(link) = m.seat_link else {
            return false;
        };
        let (entity, model, template) = (m.entity, m.model, m.template);
        let aim = m
            .turret
            .as_ref()
            .and_then(|t| Some((t.aimer.yaw_pivot?, t.aim)));
        let turn = aim.map_or(Mat4::IDENTITY, |(pivot, (yaw, _))| {
            Mat4::from_translation(pivot)
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_translation(-pivot)
        });
        let Some((prop, _)) = game.scene.props.get(entity) else {
            return false;
        };
        let at = Mat4::from_rotation_translation(prop.rotation, prop.position);
        let key = (model, template, link);
        if !self.prop_seats.contains_key(&key) {
            let seat = find_prop_seat(game, &mut self.points, &loaded.clips, model, template, link);
            eprintln!("seat: she mans emplaced gun {entity:#x}: {seat:?}");
            self.prop_seats.insert(key, seat);
        }
        let Some(seat) = self.prop_seats[&key] else {
            return false;
        };
        let Some(index) = bind(game, seat.clip) else {
            return false;
        };
        // A seat idle seat with all its clips and a turret that turns
        // about a yaw bone: the 360's seat idle (0x827FEC70).
        let idle = seat
            .aims
            .zip(aim)
            .and_then(|(a, gun)| Some((bind_seat_idle(game, a)?, gun)));
        let firing = game.combat.fire_held;
        let Some(p) = game.scene.player.as_mut() else {
            return false;
        };
        let Some((_, rig)) = p.model.as_mut() else {
            return false;
        };
        let place = match idle {
            // The seat idle: the three aim clips by the turret's pitch,
            // held by her turn from the gun, and she goes round the yaw
            // bone by her own heading, which trails the gun by up to 40
            // degrees and steps round after it (m2_engine::seat_aim).
            Some((clips, gun)) => {
                let state = match &mut self.manned_idle {
                    Some((k, st)) if *k == key => st,
                    slot => &mut slot.insert((key, Default::default())).1,
                };
                let (place, started) = seat_idle_frame(rig, state, clips, seat, gun, firing, dt);
                if let Some(s) = started {
                    eprintln!(
                        "seat: she steps round after the gun (step clip {:08x})",
                        m2_engine::seat_aim::SEAT_STEPS[s]
                    );
                }
                place
            }
            None => {
                rig.animator.play(index);
                rig.animator.advance(dt);
                turn * seat_frame(seat.at, seat.turn, seat_offset(rig, index))
            }
        };
        let forward = rig
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let frame = at * place;
        let ahead = frame.transform_vector3(Vec3::Z);
        p.facing = ahead.x.atan2(ahead.z) + forward.x.atan2(forward.y);
        p.seat_frame = Some(frame);
        p.character.position = frame.transform_point3(Vec3::ZERO);
        p.character.velocity = Vec3::ZERO;
        p.seated = true;
        true
    }

    /// Seats her in the scripts' helicopter she rides in as a passenger
    /// ([`Game::aboard_seat`]), as riders are seated: her clip's origin on
    /// the seat's hardpoint, playing the tables' `InVehicle` `Idle` clip
    /// for it. Whether she could be (else she stands there).
    fn seat_aboard(&mut self, game: &mut Game, dt: f32) -> bool {
        let State::Ready(loaded) = &self.state else {
            return false;
        };
        let Some(s) = game.aboard_seat.filter(|s| game.aboard == Some(s.copter)) else {
            return false;
        };
        let Some((spec, at)) = game.scene.flights.copter(s.copter) else {
            return false;
        };
        let key = (spec.model, s.template, s.seat);
        if !self.prop_seats.contains_key(&key) {
            let (points, clips) = (&mut self.points, &loaded.clips);
            let seat = find_prop_seat(game, points, clips, key.0, key.1, key.2);
            eprintln!("seat: she rides in {:#x}: {seat:?}", s.copter);
            self.prop_seats.insert(key, seat);
        }
        let Some(seat) = self.prop_seats[&key] else {
            return false;
        };
        let Some(index) = bind(game, seat.clip) else {
            return false;
        };
        let Some(p) = game.scene.player.as_mut() else {
            return false;
        };
        let Some((_, rig)) = p.model.as_mut() else {
            return false;
        };
        rig.animator.play(index);
        rig.animator.advance(dt);
        let forward = rig
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        let frame = at * seat_frame(seat.at, seat.turn, seat_offset(rig, index));
        let ahead = frame.transform_vector3(Vec3::Z);
        p.facing = ahead.x.atan2(ahead.z) + forward.x.atan2(forward.y);
        p.seat_frame = Some(frame);
        p.character.position = frame.transform_point3(Vec3::ZERO);
        p.character.velocity = Vec3::ZERO;
        p.seated = true;
        true
    }

    /// The doors the scripts open or shut (`Vehicle.OpenDoor`,
    /// `CloseDoor`) start to swing. From the 360 code (0x82347EE0,
    /// 0x82347F80): the door named is sent the same open or shut message
    /// her clips' door events send (0x82418BA0), and swings as those do.
    fn scripted_doors(&mut self, game: &mut Game) {
        for (guid, name, open) in std::mem::take(&mut game.door_requests) {
            let found = game.scene.vehicles.iter().enumerate().find_map(|(i, v)| {
                (v.guid == Some(guid))
                    .then(|| {
                        v.spec
                            .seating
                            .as_deref()?
                            .doors
                            .iter()
                            .find(|d| d.name == name)
                            .copied()
                    })
                    .flatten()
                    .map(|d| (i, d))
            });
            let Some((i, door)) = found else {
                eprintln!("door: the scripts' door {name:08x} of {guid:#x}: no such door here");
                continue;
            };
            request_door(&mut self.doors, i, door, open);
            eprintln!(
                "door: the scripts {} door {name:08x} of {guid:#x}",
                if open { "open" } else { "shut" }
            );
        }
    }

    /// Runs the doors swinging on every vehicle and poses their nodes
    /// ([`ParkedVehicle::door_turns`]); a door swung shut is let go.
    ///
    /// [`ParkedVehicle::door_turns`]: crate::scene::ParkedVehicle::door_turns
    fn swing_doors(&mut self, game: &mut Game, dt: f32) {
        let vehicles = &mut game.scene.vehicles;
        let mut touched: Vec<usize> = self.doors.keys().map(|k| k.0).collect();
        touched.sort_unstable();
        touched.dedup();
        for &i in &touched {
            if let Some(v) = vehicles.get_mut(i) {
                v.door_turns.clear();
            }
        }
        self.doors.retain(|&(i, name), (door, swing)| {
            let was = swing.phase;
            swing.tick(door, dt);
            if swing.phase != was {
                eprintln!(
                    "door: {name:08x} of vehicle {i} is {:?} ({:.0} degrees)",
                    swing.phase,
                    swing.angle(door).to_degrees()
                );
            }
            let Some(v) = vehicles.get_mut(i) else {
                return false;
            };
            if !swing.is_shut() {
                v.door_turns.push((door.bone, door.axis, swing.angle(door)));
            }
            !swing.is_shut()
        });
    }

    /// The door her boarding's entrance opens, if the vehicle has it and
    /// it is still on: its record and how it stands.
    fn boarding_door(&self, game: &Game, b: &crate::boarding::Boarding) -> Option<(Door, Swing)> {
        let v = game.scene.vehicles.get(b.vehicle)?;
        let seating = v.spec.seating.as_deref()?;
        let name = seating.entrance(b.entrance?)?.params.door?;
        let door = *seating.doors.iter().find(|d| d.name == name)?;
        if self.torn_off(game, b) {
            return None;
        }
        let swing = self
            .doors
            .get(&(b.vehicle, name))
            .map_or_else(|| Swing::new(&door), |d| d.1);
        Some((door, swing))
    }

    /// Whether her boarding's entrance has a door, but it is torn off (none
    /// of its panels shown): there is none to open or shut.
    fn torn_off(&self, game: &Game, b: &crate::boarding::Boarding) -> bool {
        let bone = || {
            let v = game.scene.vehicles.get(b.vehicle)?;
            let seating = v.spec.seating.as_deref()?;
            let name = seating.entrance(b.entrance?)?.params.door?;
            let bone = seating.doors.iter().find(|d| d.name == name)?.bone;
            let node = v.spec.node_names.iter().position(|&n| n == bone)?;
            let hidden = v.parts.as_ref()?.hidden(v.spec.damage.as_deref()?);
            Some(m2_engine::vehicle_door::gone(
                node,
                &v.spec.node_parents,
                &hidden,
            ))
        };
        bone().unwrap_or(false)
    }

    /// Plays her boarding of vehicle `i` ([`Game::boarding`]) on: her clip
    /// for the step at the seat, the door on the clip's events, the next
    /// step when the clip ends. Getting in, done, she sits; getting out,
    /// she stands where her last clip ends. False when no clip plays
    /// (left to run out, [`crate::boarding::UNPLAYED`]) or she is seated.
    fn board(&mut self, game: &mut Game, i: usize, dt: f32) -> bool {
        let State::Ready(loaded) = &self.state else {
            return false;
        };
        let Some(mut b) = game.boarding.clone() else {
            return false;
        };
        let Some(v) = game.scene.vehicles.get(i) else {
            return false;
        };
        let driver = m2_assets::name_hash("seat_driver");
        let seat_name = b.seat.unwrap_or(driver);
        let key = (v.spec.model, v.spec.label.to_ascii_lowercase(), seat_name);
        if !self.rider_seats.contains_key(&key) {
            let seat = find_seat(game, &mut self.points, &loaded.clips, i, Some(seat_name));
            self.rider_seats.insert(key.clone(), seat);
        }
        let Some(seat) = self.rider_seats[&key] else {
            return false;
        };
        let Some((actions, vehicles)) = loaded.clips.tables.as_ref() else {
            return false;
        };
        let door = self.boarding_door(game, &b);
        let cos = door.map(|(d, s)| s.cos(&d));
        // The clip each step plays, for her seat; a step the tables give
        // none is passed over.
        let steps = [
            Step::OpenToEnter,
            Step::Enter,
            Step::CloseAfterEnter,
            Step::OpenToExit,
            Step::Exit { door: false },
            Step::CloseAfterExit,
            Step::Transfer,
            Step::Dive,
            Step::SwimToBoat,
        ];
        let clips: Vec<(&'static str, Option<u32>)> = steps
            .iter()
            .map(|s| {
                // The table's target: the seat slid over to, else the
                // entrance.
                let target = match s {
                    Step::Transfer => b.transfer_to,
                    _ => b.entrance,
                };
                let clip = animation_table::seat_clip_row_to(
                    actions,
                    vehicles,
                    "InVehicle",
                    s.action(),
                    seat.set,
                    Some(seat_name),
                    target,
                )
                .map(|(clip, _)| clip);
                (s.action(), clip)
            })
            .collect();
        let clip_of = |step: Step| {
            clips
                .iter()
                .find(|c| c.0 == step.action())
                .and_then(|c| c.1)
        };
        let mut step = b.step;
        // A step set before any clip played (a slide over) begins now.
        let mut begun = b.step.is_some() && b.t == 0.0;
        if step.is_none() {
            step = Some(if b.exiting {
                Step::exit(cos)
            } else if b.dive.is_some() {
                Step::Dive
            } else {
                Step::enter(cos)
            });
            begun = true;
            eprintln!(
                "boarding: {} the {} (seat {seat_name:08x}, entrance {:08x?}, door {}): {:?}",
                if b.exiting { "out of" } else { "into" },
                game.scene.vehicles[i].spec.label,
                b.entrance,
                door.map_or_else(
                    || match self.torn_off(game, &b) {
                        true => "torn off, none of its parts shown".to_owned(),
                        false => "none".to_owned(),
                    },
                    |(d, s)| format!(
                        "{:08x}, {:.0} degrees open",
                        d.name,
                        s.angle(&d).to_degrees()
                    )
                ),
                step
            );
        }
        // Diving for a boat: when its time is up she is at the entrance and
        // gets in (0x8229FDE8 sends `EnterVehicle`), whatever plays.
        if let Some((from, left)) = b.dive {
            let left = left - dt;
            if left <= 0.0 {
                b.dive = None;
                b.dived = true;
                step = Some(Step::Enter);
                b.t = 0.0;
                begun = true;
                eprintln!("boarding: the dive is over: she gets in");
            } else {
                b.dive = Some((from, left));
            }
        }
        // The clip under way, or the step's after it ends.
        let mut prev = b.t;
        b.t += dt;
        let mut playing = None;
        while let Some(s) = step {
            let clip = clip_of(s).and_then(|c| Some((c, bind(game, c)?)));
            let duration = clip.and_then(|(_, index)| {
                Some(
                    game.scene.player.as_ref()?.model.as_ref()?.1.clips[index]
                        .info
                        .duration,
                )
            });
            match (clip, duration) {
                (Some((hash, index)), Some(d)) if b.t < d || d <= 0.0 && begun => {
                    playing = Some((s, hash, index, d));
                    break;
                }
                (Some(_), Some(d)) => {
                    // Its door events before it ends.
                    self.door_events_between(game, &b, clip.map(|c| c.0), prev, d);
                    b.t -= d;
                    prev = 0.0;
                }
                _ => {
                    eprintln!("boarding: no {} clip for the seat: passed over", s.action());
                }
            }
            let door = self.boarding_door(game, &b);
            step = s.next(door.map(|(d, sw)| sw.cos(&d)));
            // In, she slides over to the seat hero.lua gave her.
            if step.is_none() && !b.exiting && s != Step::Transfer && b.transfer_to.is_some() {
                step = Some(Step::Transfer);
            }
            begun = true;
            if let Some(n) = step {
                eprintln!("boarding: then {}", n.action());
            }
        }
        let Some((s, hash, index, _)) = playing else {
            // Done: seated, or out where the last clip left her.
            game.boarding = None;
            if b.exiting {
                self.finish_exit(game, &b, seat);
                return true;
            }
            eprintln!("boarding: she is seated");
            return false;
        };
        self.door_events_between(game, &b, Some(hash), prev, b.t);
        let fresh = b.step != Some(s) || begun;
        if fresh {
            if let Some((_, rig)) = game.scene.player.as_mut().and_then(|p| p.model.as_mut()) {
                // `SwimToEnterBoat` loops (its `Complete` starts it again).
                let once = s != Step::SwimToBoat;
                rig.animator
                    .play_action(index, once, m2_assets::name_hash(s.action()));
            }
            eprintln!("boarding: she plays {} (clip {hash:08x})", s.action());
        }
        b.step = Some(s);
        b.unplayed = 0.0;
        let entrance = b.entrance;
        let dive = b.dive;
        let dived = b.dived;
        game.boarding = Some(b);
        // Her clip at the seat, as she sits there.
        let scene = &mut game.scene;
        let entrance_at = entrance.and_then(|e| scene.vehicles[i].spec.entrance_at(e));
        let Some(at) = scene
            .world
            .as_ref()
            .and_then(|w| w.physics.vehicle_transform(scene.vehicles[i].id?))
        else {
            return true;
        };
        let Some(p) = scene.player.as_mut() else {
            return true;
        };
        p.off_foot();
        let Some((_, rig)) = p.model.as_mut() else {
            return true;
        };
        rig.animator.advance(dt);
        let forward = rig
            .locomotion
            .as_ref()
            .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
        // Getting in, her clips' origin is the seat, turned as it is;
        // getting out, the entrance she leaves by (0x822A2298 puts her there for the exit
        // clip). Measured on the Valiant: so placed, her first entry frame
        // stands 0.08 m from the entrance's hardpoint and her first exit
        // frame within 0.02 m of where her seated loop has her.
        let (origin, turn) = boarding_origin(s.exiting(), (seat.at, seat.turn), entrance_at);
        let ahead = at.transform_vector3(turn * Vec3::Z);
        p.facing = ahead.x.atan2(ahead.z) + forward.x.atan2(forward.y);
        let mut frame = at * seat_frame(origin, turn, seat_offset(rig, index));
        // After a dive her `EnterVehicle` plays on from the entrance she was
        // put at (0x8229FDE8 attaches her where she is, not at the seat),
        // her clip's root from where it starts. Measured on the speed boat:
        // so its clip ends 0.01 m from her seat's hardpoint, where played
        // from the seat it ended 2.4 m off.
        if dived
            && s == Step::Enter
            && let Some(e) = entrance_at.map(|p| p.with_y(seat.at.y))
        {
            let from_start = seat_offset(rig, index) - clip_start_offset(rig, index);
            frame = at * Mat4::from_translation(e + from_start);
        }
        if fresh {
            // Where she is as the clip starts, for checking its placing.
            let pelvis = rig.skeleton.pelvis().map(|k| {
                let node = rig.posed().0[k].w_axis.truncate();
                at.inverse().transform_point3(frame.transform_point3(node))
            });
            eprintln!(
                "boarding: {} played from {:.2?} (seat {:.2?}, entrance {:.2?}); her pelvis starts at {:.2?} in the vehicle's space",
                s.action(),
                origin.to_array(),
                seat.at.to_array(),
                entrance_at.map(|p| p.to_array()),
                pelvis.map(|p| p.to_array()),
            );
        }
        // Diving, she stays where she swam while `Dive` plays, then glides
        // evenly to the entrance over what is left of the dive's time
        // (0x8229FDE8: the way left is the time left over the whole),
        // turned to it.
        if let (Some((from, left)), Some(to)) = (
            dive,
            entrance
                .and_then(|e| scene.vehicles[i].spec.entrance_at(e))
                .map(|l| at.transform_point3(l)),
        ) {
            let here = if s == Step::SwimToBoat {
                to - (to - from) * (left / m2_engine::seats::DIVE_TIME)
            } else {
                from
            };
            let way = (to - from).with_y(0.0);
            let yaw = way.x.atan2(way.z);
            p.facing = yaw + forward.x.atan2(forward.y);
            frame =
                Mat4::from_rotation_translation(m2_math::glam::Quat::from_rotation_y(yaw), here);
        }
        p.seat_frame = Some(frame);
        p.character.position = frame.transform_point3(Vec3::ZERO);
        p.character.velocity = Vec3::ZERO;
        p.seated = true;
        true
    }

    /// Opens or shuts her boarding's door for the events of clip `clip`
    /// from `from` (not taken) to `to` seconds in.
    fn door_events_between(
        &mut self,
        game: &mut Game,
        b: &crate::boarding::Boarding,
        clip: Option<u32>,
        from: f32,
        to: f32,
    ) {
        let Some(hash) = clip else { return };
        if let std::collections::hash_map::Entry::Vacant(slot) = self.door_events.entry(hash) {
            let events = load(game, hash)
                .map(|c| {
                    c.events
                        .iter()
                        .filter_map(|e| {
                            Some((e.time, m2_engine::vehicle_door::door_event(&e.name)?))
                        })
                        .collect()
                })
                .unwrap_or_default();
            slot.insert(events);
        }
        let due: Vec<bool> = self.door_events[&hash]
            .iter()
            .filter(|&&(t, _)| (from < t || from == 0.0 && t <= 0.0) && t <= to)
            .map(|&(_, open)| open)
            .collect();
        if due.is_empty() {
            return;
        }
        let Some((door, swing)) = self.boarding_door(game, b) else {
            return;
        };
        let entry = self
            .doors
            .entry((b.vehicle, door.name))
            .or_insert((door, swing));
        for open in due {
            eprintln!(
                "door: clip {hash:08x} {} door {:08x}",
                if open { "opens" } else { "shuts" },
                door.name
            );
            if open {
                entry.1.open();
            } else {
                entry.1.close();
            }
        }
    }

    /// She stands where her last exit clip left her: the clip's root at
    /// its end, on the vehicle's seat frame, at the hull's height.
    fn finish_exit(&mut self, game: &mut Game, b: &crate::boarding::Boarding, seat: Seat) {
        let scene = &mut game.scene;
        let (Some(world), Some(p)) = (scene.world.as_ref(), scene.player.as_mut()) else {
            return;
        };
        let Some(v) = scene.vehicles.get(b.vehicle) else {
            return;
        };
        let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id)) else {
            return;
        };
        let end = p.seat_frame.map_or_else(
            || at.transform_point3(seat.at),
            |f| f.transform_point3(Vec3::ZERO),
        );
        let place = Vec3::new(end.x, at.transform_point3(Vec3::ZERO).y, end.z);
        let facing = p.facing;
        let local = at.inverse().transform_point3(place);
        eprintln!(
            "boarding: her exit clips end at local {:.2?}",
            local.to_array()
        );
        // Where she stands is kept unless it is not clear (0x822A2648 asks
        // 0x8229A8D8, which also fails her standing on a vehicle all round:
        // a tank's exit clips leave her on its hull); then the clear point
        // search's first place she fits (0x822A13D0, 0x8239F440). Here
        // "on the vehicle" is its body under her feet
        // ([`crate::game::on_vehicle`]) and "fits" is a clear
        // ray from the vehicle's middle at chest height; with none, she
        // gets out as without the clips.
        let inside = crate::game::on_vehicle(&world.physics, v, at, place);
        let clear = || {
            crate::game::clear_point_indexed(&world.physics, v, at)
                .map(|(k, q)| (k, q.with_y(place.y)))
        };
        match (inside, inside.then(clear).flatten()) {
            (false, _) => crate::game::get_out_at(&world.physics, v, b.seat, p, place, facing),
            (true, Some((k, q))) => {
                eprintln!("boarding: that is on the vehicle: clear point {k} instead");
                crate::game::get_out_at(&world.physics, v, b.seat, p, q, facing);
            }
            (true, None) => {
                eprintln!(
                    "boarding: that is on the vehicle, no clear point: out as without the clips"
                );
                crate::game::get_out(&world.physics, v, b.seat, p);
            }
        }
        p.seated = false;
        p.seat_frame = None;
        game.ride = None;
    }

    /// Where she is in the hijacked vehicle's space (x right, y up, z
    /// ahead), and the vehicle's model-space bounds: for checking her
    /// clips' placing.
    pub fn her_in_vehicle(&self, game: &Game) -> Option<(Vec3, (Vec3, Vec3), String)> {
        let a = self.active.as_ref()?;
        let v = game.scene.vehicles.get(a.vehicle)?;
        let at = game
            .scene
            .world
            .as_ref()?
            .physics
            .vehicle_transform(v.id?)?;
        let p = game.scene.player.as_ref()?;
        // Her clip, how far in, its root and her pelvis height as drawn.
        let mut body = String::new();
        if let Some((_, rig)) = &p.model
            && let Some((clip, t)) = rig.animator.current()
            && let Some(c) = rig.clips.get(clip)
        {
            let raw = c.sample(&rig.skeleton, t.min(c.info.duration));
            let root = raw.0.get(rig.skeleton.root()).map(|l| l.translation);
            let pelvis = rig.skeleton.pelvis().map(|i| {
                rig.skeleton
                    .model_matrices(&rig.animator.pose(&rig.skeleton, &rig.clips))[i]
                    .w_axis
                    .y
            });
            body = format!(
                "clip {:08x} t {t:.2}/{:.2} root {:.2?} pin {:.2?} pelvis {pelvis:.2?}",
                c.hash,
                c.info.duration,
                root.map(|r| r.to_array()),
                c.info.pin.to_array()
            );
        }
        Some((
            at.inverse().transform_point3(p.character.position),
            v.spec.bounds,
            body,
        ))
    }

    /// Whether the crewman of the hijack in reach is loaded to be drawn
    /// (asking for him if not). For testing: a player walks up to it.
    pub fn crew_in(&self, game: &mut Game) -> bool {
        self.near
            .as_ref()
            .is_some_and(|c| crew_kind(game, &c.crew).is_some())
    }

    /// Whether the scripts have loaded (or failed to).
    pub fn loading(&self) -> bool {
        matches!(self.state, State::Loading(_))
    }

    /// A hijack is under way.
    pub fn running(&self) -> bool {
        self.active.is_some()
    }

    /// She is `hero` from now on, whole at `max` health: the loaded
    /// scripts' player takes their name, labels and health
    /// ([`crate::mission::set_hero`]). Scripts still loading start as
    /// whoever she is then.
    pub fn set_hero(&mut self, hero: crate::hero::Hero, max: f32) {
        if let State::Ready(l) = &mut self.state {
            crate::mission::set_hero(&mut l.mission, hero, max, "hijacks");
        }
    }
}

/// Carries out the scripts' hijack commands and ends the actions due.
/// False once the hijack is over.
///
/// A failed one is over at `Vehicle.HijackAbortDone`, or, for a script that
/// never calls it (`tankhijack`, the F-35B's), once it has her back up
/// (`Upright` `Idle`) after `Vehicle.HijackAbort`. From the 360 code:
/// `HijackAbort` alone frees her. It unlinks her from the vehicle, clears
/// what holds her still and posts rider event 1 (0x822A3758), on which the
/// minigame's layer lets go of her pad (0x822A3C48) and she gets her on-foot
/// one back (0x82443DE0). `HijackAbortDone` (0x82347A18) only forgets the
/// script's record. Inferred: down until the script gets her up, she can do
/// nothing with the pad before.
fn follow(
    active: &mut Option<Active>,
    scripts_shown: &mut HashMap<(u32, String), bool>,
    clips: &ClipTimes,
    mission: &mut Mission,
    commands: Vec<Command>,
    game: &mut Game,
) -> bool {
    let Some(a) = active else {
        return false;
    };
    let now = mission.now();
    // The vehicle's own clip started alongside, for actions whose clip
    // the tables don't give.
    let alongside = commands.iter().find_map(|c| match c {
        Command::Hijack(HijackCommand::PlayAnimation { clip, channel, .. })
            if channel == "hijack" =>
        {
            clips.lengths.get(&m2_assets::name_hash(clip)).copied()
        }
        _ => None,
    });
    let mut over = false;
    let mut up = false;
    let mut started = false;
    for c in commands {
        if let Command::Hijack(HijackCommand::PlayAnimation { clip, channel, .. }) = &c
            && channel == "hijack"
        {
            a.vehicle_clip = load(game, m2_assets::name_hash(clip));
            // The hatch is thrown open in one of the vehicle's sections
            // (the scripts name them `..._section01_fb` to `06`): the
            // first that turns it gives its roof.
            if a.roof.is_none()
                && let Some(n) = &a.vehicle_nodes
            {
                let lower = clip.to_ascii_lowercase();
                let sections: Vec<String> = match lower.find("section") {
                    Some(at) => (1..=6)
                        .map(|k| format!("{}section{k:02}{}", &lower[..at], &lower[at + 9..]))
                        .collect(),
                    None => vec![lower.clone()],
                };
                a.hatch = sections.iter().find_map(|s| {
                    let c = load(game, m2_assets::name_hash(s))?;
                    hatch_at(n, &c)
                });
                a.roof = a.hatch.map(|h| h.y);
                eprintln!("hijack: the hatch's roof {:.2?} m up", a.roof);
            }
            // From her first clip at the hatch on (the climb up), she stands
            // on its roof as she does holding the pistol there.
            if a.lift_known.is_none()
                && let (Some(roof), Some(set)) = (a.roof, a.set)
                && let Some((hash, _)) = clips.clip("InVehicle", "ActionHijackHijackerDLoopA", set)
                && let Some(feet) = bind(game, hash).and_then(|i| her_feet(Some(i), game))
            {
                a.lift = Some(roof - feet);
                a.lift_known = Some(roof - feet);
                eprintln!(
                    "hijack: her clips {:.2} m up (her feet {feet:.2} m in her pistol loop {hash:08x}, on the hatch's roof)",
                    roof - feet
                );
            }
            a.hatch_sought = true;
            a.vehicle_started = now;
            started = true;
        }
        // The hijack's blasts (the hatch blown open, a grenade): fire
        // and smoke only, not a blast that wrecks what is near; a
        // grenade's size (inferred).
        if let Command::Spawn { what, position, .. } = &c
            && what.to_ascii_lowercase().contains("explosion")
        {
            eprintln!("hijack: {what}");
            game.combat.effects.push((
                crate::combat::Effect::Fire {
                    at: Vec3::from(*position),
                    size: 2.0,
                },
                0.6,
                0.6,
            ));
            // The template the script spawns, its own effects.
            game.combat.show_fx(what, Vec3::from(*position));
        }
        // The scripts hold her, the vehicle and its crewman invincible
        // from start to end (reason "Hijack"). The crewman is only drawn,
        // nothing hits him.
        if let Command::Invincible { guid, on } = c {
            if guid == a.hero {
                eprintln!("hijack: the scripts hold her invincible: {on}");
                game.combat.hijack_invincible = on;
            } else if guid == a.vehicle_guid {
                game.combat.hijack_vehicle = on.then_some(a.vehicle);
            }
            continue;
        }
        // `Vehicle.StartTankHijackMotion` and its stop: kept until told
        // otherwise ([`crate::game::hold_hijack_steer`]).
        if let Command::Vehicle(VehicleCommand::TankHijackSteer { vehicle, steer }) = c {
            if vehicle == a.vehicle_guid {
                eprintln!("hijack: the scripts steer the vehicle at {steer}");
                let id = game.scene.vehicles.get(a.vehicle).and_then(|v| v.id);
                game.hijack_steer = id.filter(|_| steer != 0.0).map(|id| (id, steer));
            }
            continue;
        }
        let Command::Hijack(h) = c else {
            continue;
        };
        match h {
            // Her hold broken, the crewman drives again.
            HijackCommand::Aborted { hero } if hero == a.hero => {
                game.hijack_steer = None;
                a.aborted = true;
            }
            HijackCommand::State {
                guid,
                state,
                action,
            } => {
                a.actions.retain(|x| x.0 != guid);
                // The crewman's, as the driver's seat has them (the tables
                // give the hijackee's actions by seat), else anyone's.
                let driver = m2_assets::name_hash("seat_driver");
                let clip = a.set.and_then(|set| {
                    (guid == a.crewman)
                        .then(|| clips.seat_clip(&state, &action, set, driver))
                        .flatten()
                        .or_else(|| clips.clip(&state, &action, set))
                });
                if guid == a.crewman && clip.is_none() {
                    eprintln!("hijack: no clip for the crewman's {state} {action}");
                }
                if guid == a.hero {
                    a.camera.stage(&action);
                }
                if guid == a.hero
                    && let Some((hash, _)) = clip
                {
                    a.clip = play(game, hash, m2_assets::name_hash(&action));
                    started = true;
                }
                // Off the vehicle she stays where she is, whatever plays
                // (0x822A3758 leaves her at her place as she is unlinked).
                let upright = state.eq_ignore_ascii_case("Upright");
                if guid == a.hero && (upright || a.aborted) {
                    a.clip = None;
                    up |= upright && a.aborted && action.eq_ignore_ascii_case("Idle");
                }
                if guid == a.crewman
                    && let Some((hash, _)) = clip
                {
                    let looping = action.to_ascii_lowercase().contains("loop");
                    hijackee(a, game, hash, looping);
                }
                if !action.eq_ignore_ascii_case("Idle") {
                    let own = clip.and_then(|c| c.1);
                    let seconds = own.or(alongside).unwrap_or(UNKNOWN_CLIP);
                    a.actions.push((guid, now + seconds));
                }
            }
            HijackCommand::Completed { hero } if hero == a.hero => {
                eprintln!("hijack: done");
                if let Some(p) = &mut game.scene.player {
                    p.down = false;
                    // The seat's camera starts afresh as she drives.
                    p.chase_target = None;
                }
                // Seen in the seat or not as the scripts left her (gone in
                // through the hatch, hidden).
                if let (Some(on), Some(v)) = (a.shown, game.scene.vehicles.get(a.vehicle)) {
                    let key = (v.spec.model, v.spec.label.to_ascii_lowercase());
                    eprintln!(
                        "seat: {}: the hijack scripts left her {}: so she is in its seat (over the seat's guess)",
                        key.1,
                        if on { "shown" } else { "hidden" }
                    );
                    scripts_shown.insert(key, on);
                }
                // The driver is out (the scripts remove or kill him).
                if let Some(v) = game.scene.vehicles.get_mut(a.vehicle) {
                    v.crew
                        .retain(|(seat, _)| !seat.to_ascii_lowercase().contains("driver"));
                }
                if let Some(p) = &mut game.scene.player {
                    p.driving = Some(a.vehicle);
                    p.landed = true;
                }
                game.foes_get_out(a.vehicle);
                over = true;
            }
            // Whether the scripts hide her (gone in through the hatch)
            // tells whether she is seen in the seat (taken when done).
            HijackCommand::Visible { guid, on } if guid == a.hero => {
                eprintln!(
                    "hijack: the scripts {} her",
                    if on { "show" } else { "hide" }
                );
                a.shown = Some(on);
            }
            HijackCommand::Visible { guid, on } if guid == a.crewman => {
                if let Some(h) = &mut a.hijackee {
                    h.shown = on;
                }
            }
            HijackCommand::AbortDone { hero } if hero == a.hero => {
                failed(game);
                over = true;
            }
            // A missed press shakes her pad (`Pg.Rumble(hijacker, s)`).
            HijackCommand::Rumble { guid, seconds } if guid == a.hero => {
                eprintln!("hijack: pad shakes {seconds:.1} s");
                game.rumble.push(f64::from(seconds));
            }
            _ => {}
        }
    }
    // No `HijackAbortDone` with it: none comes.
    if up && !over {
        failed(game);
        mission.forget_hijack(a.hero);
        over = true;
    }
    if a.first.is_none() {
        a.first = a.clip;
    }
    if started && let Some((gap, spread, across)) = lift(a, game) {
        eprintln!("hijack: hand to pistol {gap:.2} m, spread {spread:.2}, across {across:.2} m");
        if a.lift.is_none() && a.clip == a.first {
            a.lift = Some(gap - FIRST_GAP);
            eprintln!("hijack: her clips {:.2} m up", gap - FIRST_GAP);
        }
        // Holding the pistol (her hand keeps one height from it all
        // clip long), her hand is where it is: that height lifts her
        // clips from then on.
        // Holding the pistol at the hatch, she stands on the roof the
        // hatch is set in (the footage: on the turret, the crewman half
        // out of the hatch): her feet there lift her clips from then on.
        if a.clip != a.first
            && spread < GRIP_SPREAD
            && let Some(roof) = a.roof
            && let Some(feet) = her_feet(a.clip, game)
        {
            a.grips.push(roof - feet);
            let mut g = a.grips.clone();
            g.sort_by(f32::total_cmp);
            let lift = g[g.len() / 2];
            if a.lift != Some(lift) {
                eprintln!(
                    "hijack: her clips {lift:.2} m up (her feet {feet:.2} m on the hatch's roof {roof:.2} m, {} clips)",
                    g.len()
                );
            }
            a.lift = Some(lift);
        }
    }
    if started && let Some(g) = feet_over_hull(a, game) {
        eprintln!(
            "hijack: her feet {g:.2} m over the hull under them (below 0: under its top), as she is placed"
        );
    }
    let (done, left): (Vec<_>, Vec<_>) = a.actions.iter().partition(|x| x.1 <= now);
    a.actions = left;
    for (g, _) in done {
        mission.action_finished(g);
    }
    // Over, these scripts run no more: a hold they left on ends here.
    if over {
        game.combat.hijack_invincible = false;
        game.combat.hijack_vehicle = None;
        game.hijack_steer = None;
        mission.world().borrow_mut().invincible.clear();
    }
    // Over, the vehicle's parts are its own again.
    if over && let Some(v) = game.scene.vehicles.get_mut(a.vehicle) {
        v.hijack_nodes.clear();
    }
    !over
}

/// The hijack failed: she is on foot again.
fn failed(game: &mut Game) {
    eprintln!("hijack: failed");
    if let Some(p) = &mut game.scene.player {
        p.down = false;
        p.chase_target = None;
    }
}

/// Puts her on foot beside the nearest hijackable vehicle with a driver
/// whose name holds `want` (any, if `None`), on the side of its entrance;
/// the vehicle's index. For testing (`--hijack`).
pub fn beside(game: &mut Game, hijacks: &mut Hijacks, want: Option<&str>) -> Option<usize> {
    if hijacks.by_model.is_none() {
        hijacks.by_model = Some(hijackable(&game.scene.world.as_ref()?.index.template_db));
    }
    let by_model = hijacks.by_model.as_ref()?;
    let here = game.focus();
    let world = game.scene.world.as_ref()?;
    let (i, at) = game
        .scene
        .vehicles
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.wrecked && by_model.contains_key(&v.spec.model))
        .filter(|(_, v)| driver(&v.crew).is_some() || hijacks.crew.is_some())
        .filter(|(_, v)| {
            want.is_none_or(|w| {
                (w == "helicopter" && v.spec.is_helicopter())
                    || v.spec.label.to_ascii_lowercase().contains(w)
            })
        })
        .filter_map(|(i, v)| Some((i, world.physics.vehicle_transform(v.id?)?)))
        .min_by(|a, b| {
            let d = |m: &m2_math::glam::Mat4| m.transform_point3(Vec3::ZERO).distance(here);
            d(&a.1).total_cmp(&d(&b.1))
        })?;
    let v = &game.scene.vehicles[i];
    let (lo, hi) = v.spec.bounds;
    let door = v.spec.door.unwrap_or(Vec3::ZERO);
    // Out from the hull on the entrance's side, a metre clear.
    let x = if door.x < 0.0 { lo.x - 1.0 } else { hi.x + 1.0 };
    let spot = at.transform_point3(Vec3::new(x, hi.y, door.z.clamp(lo.z, hi.z)));
    let p = game.scene.player.as_mut()?;
    p.driving = None;
    p.character.position = spot;
    p.character.velocity = Vec3::ZERO;
    p.landed = false;
    game.on_foot = true;
    eprintln!(
        "hijack: beside the {} ({}), crew {:?}",
        v.spec.label, by_model[&v.spec.model].0, v.crew
    );
    Some(i)
}

/// The vehicles' pistol prop (`bone_pistol`), which their hijack clips
/// move with her hand.
const PISTOL: u32 = 0xcea4_a847;

/// Clip `hash` from the archive.
fn load(game: &mut Game, hash: u32) -> Option<Clip> {
    let bytes = game
        .scene
        .source
        .as_mut()?
        .asset(hash, ANIMATION_TYPE)
        .ok()?;
    Clip::parse(&bytes).ok()
}

/// A step of her crawl out of an overturned vehicle
/// ([`crate::boarding::Boarding::crawl`]): slid along her way with
/// `Prone` `CrawlExitVehicle` looping (0x8239F010), facing along it; at
/// its end she is out and gets up ([`crate::combat::Combat`]). False when
/// she isn't crawling, or has no clip for it (left to run out).
fn crawl_step(game: &mut Game, dt: f32) -> bool {
    let Some(mut b) = game.boarding.clone() else {
        return false;
    };
    let Some(way) = &mut b.crawl else {
        return false;
    };
    let first = way.gone == 0.0;
    let there = way.step(dt);
    let (at, yaw) = way.at();
    let end = way.to;
    let scene = &mut game.scene;
    let (Some(p), Some(world)) = (scene.player.as_mut(), scene.world.as_ref()) else {
        return false;
    };
    p.off_foot();
    let (Some((_, rig)), Some(clip)) = (p.model.as_mut(), p.moves.crawl_out[0]) else {
        return false;
    };
    let forward = rig
        .locomotion
        .as_ref()
        .map_or(m2_math::glam::Vec2::Y, |l| l.forward);
    let facing = yaw + forward.x.atan2(forward.y);
    if there {
        crate::game::get_out_at(
            &world.physics,
            &scene.vehicles[b.vehicle],
            b.seat,
            p,
            end,
            facing,
        );
        p.seated = false;
        p.seat_frame = None;
        p.crawled_out = true;
        game.boarding = None;
        game.ride = None;
        return true;
    }
    if first {
        let action = m2_engine::blend::action::CRAWL_EXIT_VEHICLE;
        rig.animator.play_action(clip, false, action);
        let pose = rig.animator.pose(&rig.skeleton, &rig.clips);
        let pelvis = rig
            .skeleton
            .pelvis()
            .map(|n| rig.skeleton.model_matrices(&pose)[n].w_axis.y);
        eprintln!(
            "crawl: clip {:08x}, pelvis {pelvis:.2?} m up, at {:?} times its speed",
            rig.clips[clip].hash,
            rig.time_scales.get(&rig.clips[clip].hash)
        );
    }
    // The clip's row plays it at its own rate (1.5).
    let rate = rig.time_scales.get(&rig.clips[clip].hash);
    rig.animator
        .advance(dt * rate.map_or(1.0, |r| r.0).max(0.0));
    let turn = m2_math::glam::Quat::from_rotation_y(yaw);
    p.facing = facing;
    p.seat_frame = Some(Mat4::from_rotation_translation(turn, at));
    p.character.position = at;
    p.character.velocity = Vec3::ZERO;
    p.seated = true;
    b.unplayed = 0.0;
    game.boarding = Some(b);
    true
}

/// Her right hand's height below the pistol, metres, in her first clip
/// when that clip plays at the vehicle's origin: the pistol still rests
/// on the vehicle. Inferred from rounds H18 and H19: on both the M1A2
/// and the AMX30 the first clip's gap is 1.10-1.17 m more than the gap
/// while she holds the pistol (when it should be about none), and the
/// M1A2's clips, which fit its hull unlifted, give 1.08.
const FIRST_GAP: f32 = 1.1;

/// A clip whose hand-to-pistol height strays less than this, metres, has
/// her holding the pistol all through (round H20's loops: 0.06-0.12 m;
/// her clips reaching for it or struggling stray 0.5 m and more).
/// Inferred.
const GRIP_SPREAD: f32 = 0.25;

/// The crewman's clip `hash` bound to his kind's skeleton and playing
/// (looped, or once): he is drawn from now on, if his kind is in.
/// The kind the crewman of template `template` is drawn as, asking for
/// his model the first time (`None` till it is in). A template with no
/// model of its own and no people's kind by name (the testing aid's
/// `Mook`) is drawn as a plain VZ soldier (invented stand-in).
fn crew_kind(game: &mut Game, template: &str) -> Option<usize> {
    let model = game
        .scene
        .world
        .as_ref()
        .and_then(|w| w.index.template_db.get(template).and_then(|t| t.model));
    let people = &mut game.scene.people;
    people.rider_kind(template, model).or_else(|| {
        model
            .is_none()
            .then(|| people.kind_for("VZ Soldier"))
            .flatten()
    })
}

fn hijackee(a: &mut Active, game: &mut Game, hash: u32, looping: bool) {
    let Some(kind) = crew_kind(game, &a.crew) else {
        // His model is still loading: he takes this clip up once it is in.
        if a.pending.is_none() {
            eprintln!("hijack: the crewman ({}) isn't loaded yet", a.crew);
        }
        a.pending = Some((hash, looping, 0.0));
        return;
    };
    a.pending = None;
    let Some(clip) = load(game, hash) else {
        return;
    };
    let k = &game.scene.people.kinds[kind];
    let Some(bound) = bind_rider(hash, clip, &k.rig.skeleton, &k.role) else {
        eprintln!(
            "hijack: the crewman's clip {hash:08x} doesn't bind to {}",
            k.role
        );
        return;
    };
    let mut rig = crate::scene::Rig {
        clips: std::sync::Arc::new(vec![bound]),
        locomotion: None,
        animator: Default::default(),
        cues: Vec::new(),
        aim: None,
        two_handed: false,
        ..k.rig.clone()
    };
    if looping {
        rig.animator.play(0);
    } else {
        rig.animator.play_once(0);
    }
    let (shown, outfit) = match a.hijackee.take() {
        Some(h) if h.kind == kind => (h.shown, h.outfit),
        _ => (true, game.scene.people.dress_as(kind, &a.crew)),
    };
    // Where his clip has him (the vehicle's space, unlifted), for the log.
    let c = &rig.clips[0];
    let mid = c.sample(&rig.skeleton, c.info.duration * 0.5);
    let pelvis = rig
        .skeleton
        .pelvis()
        .map(|i| rig.skeleton.model_matrices(&mid)[i].w_axis.truncate());
    eprintln!(
        "hijack: the crewman ({}) plays {hash:08x}, his pelvis mid-clip at {:.2?}",
        game.scene.people.kinds[kind].role,
        pelvis.map(|p| p.to_array())
    );
    a.crew_first = a.crew_first.or(pelvis);
    a.crew_clips += 1;
    if let (Some(m), Some(p)) = (a.crew_offset, pelvis) {
        eprintln!(
            "hijack: so he is at {:.2?} on the vehicle",
            m.transform_point3(p).to_array()
        );
    }
    a.hijackee = Some(Hijackee {
        kind,
        outfit,
        rig,
        shown,
    });
}

/// Draws the crewman (unless the scripts hide him) where his clip has
/// him, from the place [`crew_frame`] gives all his clips.
fn draw_hijackee(a: &mut Active, game: &mut Game, dt: f32) {
    // His clip waiting on his model: taken up as far in as it has got.
    if let Some((hash, looping, waited)) = a.pending {
        a.pending = Some((hash, looping, waited + dt));
        if crew_kind(game, &a.crew).is_some() {
            hijackee(a, game, hash, looping);
            if let Some(h) = &mut a.hijackee {
                h.rig.animator.seek(waited + dt);
                eprintln!(
                    "hijack: the crewman is in, {:.1} s into his clip",
                    waited + dt
                );
            }
        }
    }
    let Some(h) = &mut a.hijackee else { return };
    h.rig.advance(dt);
    // His clips don't share hers' place in the vehicle: where they go is
    // worked out once his first is known ([`crew_frame`]), and the hatch
    // looked for where he is to be fitted to it: undrawn till then.
    let sought = a.hatch_sought || a.crew_clips > 1;
    if a.crew_offset.is_none()
        && !awaits_hatch(a.crew_loop.is_some(), a.hatch.is_some(), sought)
        && let Some(first) = a.crew_first
    {
        let skeleton = game.scene.people.kinds[h.kind].rig.skeleton.clone();
        // His pelvis in a clip of his, the median by height.
        let mut pelvis_in = |hash: u32| -> Option<Vec3> {
            let clip = load(game, hash)?;
            let c = m2_engine::BoundClip::bind(hash, clip.clone(), &skeleton)
                .or_else(|| m2_engine::BoundClip::bind_family(hash, clip, &skeleton))?;
            let i = skeleton.pelvis()?;
            let mut at: Vec<Vec3> = (0..8)
                .map(|k| {
                    let pose = c.sample(&skeleton, c.info.duration * k as f32 / 7.0);
                    skeleton.model_matrices(&pose)[i].w_axis.truncate()
                })
                .collect();
            at.sort_by(|p, q| p.y.total_cmp(&q.y));
            Some(at[at.len() / 2])
        };
        let hatch = a.hatch.zip(a.crew_loop.and_then(&mut pelvis_in));
        let idle = a.crew_idle.and_then(&mut pelvis_in);
        let seat = (game.scene.vehicles.get(a.vehicle))
            .and_then(|v| v.spec.seat)
            .map(|at| at + idle.unwrap_or(Vec3::ZERO));
        let fit = crew_fit(first, hatch, seat);
        let placed = crew_frame(a.entrance_at, fit, first);
        eprintln!(
            "hijack: the crewman's clips placed by {:?}, origin at {:.2?}; he is at {:.2?} mid first clip (hatch and his loop's pelvis {hatch:.2?}, seated he is at {seat:.2?}, fit {fit:.2?}, entrance {:.2?})",
            placed.map(|p| p.1),
            placed.map(|p| p.0.w_axis.truncate().to_array()),
            placed.map(|p| p.0.transform_point3(first).to_array()),
            a.entrance_at,
        );
        a.crew_offset = placed.map(|p| p.0);
    }
    let Some(offset) = a.crew_offset else {
        return;
    };
    if !h.shown {
        return;
    }
    let scene = &mut game.scene;
    let Some(at) = scene
        .world
        .as_ref()
        .zip(scene.vehicles.get(a.vehicle).and_then(|v| v.id))
        .and_then(|(w, id)| w.physics.vehicle_transform(id))
    else {
        return;
    };
    let Some(((_, t), c)) = h
        .rig
        .animator
        .current()
        .and_then(|cur| Some((cur, h.rig.clips.get(cur.0)?)))
    else {
        return;
    };
    let pose = c.sample(&h.rig.skeleton, t.min(c.info.duration));
    let Some(root) = pose.0.get(h.rig.skeleton.root()).map(|l| l.translation) else {
        return;
    };
    let off = Vec3::new(root.x - c.info.pin.x, 0.0, root.z - c.info.pin.y);
    scene.riders.push(Rider {
        vehicle: a.vehicle,
        seat: 0,
        kind: h.kind,
        rig: h.rig.clone(),
        outfit: h.outfit.clone(),
        frame: at * offset * Mat4::from_translation(off),
        body: m2_engine::weapons::SeatedBody::READ,
        prop: None,
        guid: None,
        seat_idle: None,
    });
}

/// A vehicle model's nodes, for its hijack clip to move.
fn vehicle_nodes(
    source: &mut m2_engine::AssetSource<BufReader<File>>,
    model: u32,
) -> Option<VehicleNodes> {
    let data = source.model(model).ok()?;
    let m = data.parse().ok()?;
    Some(VehicleNodes {
        locals: m.nodes.iter().map(|n| Mat4::from(n.local)).collect(),
        parents: m.nodes.iter().map(|n| n.parent).collect(),
        names: m.nodes.iter().map(|n| n.name_hash).collect(),
    })
}

/// The model-space matrices of the nodes clip `clip` moves at `t`
/// seconds, and every node under them: (node, matrix).
fn clip_nodes(nodes: &VehicleNodes, clip: &Clip, t: f32) -> Vec<(usize, Mat4)> {
    let sample = clip.sample(t.clamp(0.0, clip.header.duration));
    let moved: Vec<(usize, Mat4)> = clip
        .track_nodes
        .iter()
        .enumerate()
        .filter_map(|(track, &name)| {
            let i = nodes.names.iter().position(|&n| n == name)?;
            let s = sample.get(track)?;
            let (p, r) = (s.translation, s.rotation);
            Some((
                i,
                Mat4::from_rotation_translation(
                    m2_math::glam::Quat::from_xyzw(r.x, r.y, r.z, r.w).normalize(),
                    Vec3::new(p.x, p.y, p.z),
                ),
            ))
        })
        .collect();
    posed_under(nodes, &moved)
}

/// The model-space matrices of nodes given new local transforms
/// (`moved`: node, local), and of every node under them; the rest are
/// left out (they stand as posed).
fn posed_under(nodes: &VehicleNodes, moved_locals: &[(usize, Mat4)]) -> Vec<(usize, Mat4)> {
    let mut locals = nodes.locals.clone();
    let mut moved = vec![false; locals.len()];
    for &(i, m) in moved_locals {
        if let Some(l) = locals.get_mut(i) {
            *l = m;
            moved[i] = true;
        }
    }
    let mut out = Vec::new();
    for i in 0..locals.len() {
        let (mut m, mut at, mut any) = (Mat4::IDENTITY, Some(i as u16), false);
        while let Some(n) = at {
            let n = usize::from(n);
            m = locals[n] * m;
            any |= moved[n];
            at = nodes.parents[n];
        }
        if any {
            out.push((i, m));
        }
    }
    out
}

/// How high her clip must play for her right hand to be where the
/// vehicle's clip puts the pistol: the median over the two clips' frames,
/// in height only, how far it strays (max - min), and the median distance
/// between them across (x, z, as her clip plays in the vehicle's space).
/// None without both clips or the prop.
fn lift(a: &Active, game: &Game) -> Option<(f32, f32, f32)> {
    let (vehicle, parent) = (a.vehicle_clip.as_ref()?, a.pistol_parent?);
    let track = vehicle.track_nodes.iter().position(|&n| n == PISTOL)?;
    // The pistol where the vehicle's clip has it, through every node
    // above it that the clip moves too; else under its parent at rest.
    let nodes = a.vehicle_nodes.as_ref();
    let node = nodes.and_then(|n| n.names.iter().position(|&h| h == PISTOL));
    let pistol_at = |t: f32| -> Option<Vec3> {
        if let (Some(nodes), Some(i)) = (nodes, node)
            && let Some(&(_, m)) = clip_nodes(nodes, vehicle, t).iter().find(|x| x.0 == i)
        {
            return Some(m.transform_point3(Vec3::ZERO));
        }
        let at = vehicle.sample(t).get(track)?.translation;
        Some(parent.transform_point3(Vec3::new(at.x, at.y, at.z)))
    };
    let (_, rig) = game.scene.player.as_ref()?.model.as_ref()?;
    let hers = rig.clips.get(a.clip?)?;
    let (hand, _) = crate::combat::hands(&rig.skeleton)?;
    let end = hers.info.duration.min(vehicle.header.duration);
    let (mut ups, mut across) = (Vec::new(), Vec::new());
    let mut t = 0.0;
    while t <= end {
        // Unpinned, her clip's root where it carries her about the
        // vehicle ([`Hijacks::place`]).
        let pose = hers.sample(&rig.skeleton, t);
        let hand_at = rig.skeleton.model_matrices(&pose)[hand].w_axis.truncate();
        let pistol = pistol_at(t)?;
        if (t - end * 0.5).abs() < STEP * 0.5 {
            eprintln!(
                "hijack: mid-clip hand {:.2?}, pistol {:.2?} (the vehicle's space)",
                hand_at.to_array(),
                pistol.to_array()
            );
        }
        ups.push(pistol.y - hand_at.y);
        across.push((pistol - hand_at).truncate_y().length());
        t += STEP;
    }
    ups.sort_by(f32::total_cmp);
    across.sort_by(f32::total_cmp);
    Some((
        *ups.get(ups.len() / 2)?,
        ups.last()? - ups.first()?,
        *across.get(across.len() / 2)?,
    ))
}

/// Where (the vehicle's space, at rest) the node its hijack clip
/// turns furthest: the hatch lid thrown open, hinged on the roof it is
/// set in. The props the clip carries (the pistol, the grenade) are left
/// out. None when the clip turns nothing.
fn hatch_at(nodes: &VehicleNodes, clip: &Clip) -> Option<Vec3> {
    let props = [PISTOL, m2_assets::name_hash("bone_grenade")];
    let (first, last) = (clip.sample(0.0), clip.sample(clip.header.duration));
    let quat = |r: m2_math::RawQuat| m2_math::glam::Quat::from_xyzw(r.x, r.y, r.z, r.w);
    let (track, _) = clip
        .track_nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| !props.contains(n))
        .filter_map(|(k, _)| {
            let (a, b) = (quat(first.get(k)?.rotation), quat(last.get(k)?.rotation));
            Some((k, a.normalize().angle_between(b.normalize())))
        })
        .filter(|&(_, turn)| turn > 0.2)
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let i = nodes
        .names
        .iter()
        .position(|&n| n == clip.track_nodes[track])?;
    let mut at = Some(i as u16);
    let mut m = Mat4::IDENTITY;
    while let Some(n) = at {
        m = nodes.locals[usize::from(n)] * m;
        at = nodes.parents[usize::from(n)];
    }
    Some(m.w_axis.truncate())
}

/// Her feet's height in her clip as it plays (the vehicle's space, not
/// lifted): the lowest of her nodes, the median over the clip.
fn her_feet(clip: Option<usize>, game: &Game) -> Option<f32> {
    let (_, rig) = game.scene.player.as_ref()?.model.as_ref()?;
    let hers = rig.clips.get(clip?)?;
    let mut lows: Vec<f32> = (0..8)
        .filter_map(|k| {
            let pose = hers.sample(&rig.skeleton, hers.info.duration * k as f32 / 7.0);
            rig.skeleton
                .model_matrices(&pose)
                .iter()
                .map(|m| m.w_axis.y)
                .min_by(f32::total_cmp)
        })
        .collect();
    lows.sort_by(f32::total_cmp);
    lows.get(lows.len() / 2).copied()
}

/// Runs the camera of the hijack `active` for one frame, if there is one.
/// With `log` on (`--hijack-camera-log`), gives the frame's line.
fn film(
    log: bool,
    active: Option<&mut Active>,
    physics: &m2_engine::Physics,
    p: &mut crate::player::Player,
    vehicles: &[crate::scene::ParkedVehicle],
    dt: f32,
) -> Option<String> {
    let a = active?;
    let vehicle = &vehicles[a.vehicle];
    let s = crate::hijack_camera::Scene {
        physics,
        vehicle,
        id: vehicle.id?,
        chest: chest(p),
        shown: a.shown != Some(false),
    };
    if let Some(shot) = a.camera.step(p, &s, dt) {
        eprintln!("hijack camera: {shot}");
    }
    if !log {
        return None;
    }
    crate::hijack_camera_log::line(&s, &a.camera, p)
}

/// Her chest as she is drawn, in the world: over her pelvis, as her clip
/// has it, else over where she stands (both heights invented).
fn chest(p: &crate::player::Player) -> Vec3 {
    let pelvis = p.model.as_ref().and_then(|(_, rig)| {
        let pose = rig.animator.pose(&rig.skeleton, &rig.clips);
        let at = rig.skeleton.model_matrices(&pose);
        Some(at.get(rig.skeleton.pelvis()?)?.w_axis.truncate())
    });
    match pelvis {
        Some(at) => p.model_matrix().transform_point3(at) + Vec3::Y * 0.35,
        None => p.character.position + Vec3::Y * 1.3,
    }
}

/// Where her hijack clips' origin is, the vehicle's space: the driver's
/// `seat`, else the vehicle's origin, `lift` up.
fn her_origin(seat: Option<Vec3>, lift: Option<f32>) -> Vec3 {
    seat.unwrap_or(Vec3::Y * lift.unwrap_or(0.0))
}

/// How far her lowest point (her feet, mostly) is above the vehicle
/// under it, metres, at the middle of her clip as [`Hijacks::place`]
/// places her: the median of a few frames of it that are over the
/// vehicle. For the log: standing on the hull it is about 0, below it
/// under 0.
fn feet_over_hull(a: &Active, game: &Game) -> Option<f32> {
    let scene = &game.scene;
    let world = scene.world.as_ref()?;
    let id = scene.vehicles.get(a.vehicle)?.id?;
    let at = world.physics.vehicle_transform(id)?;
    let (_, rig) = scene.player.as_ref()?.model.as_ref()?;
    let hers = rig.clips.get(a.clip?)?;
    let seat = scene.vehicles[a.vehicle].spec.seat;
    let origin = her_origin(seat, a.lift.filter(|_| a.clip != a.first));
    let mut gaps: Vec<f32> = (1..8)
        .filter_map(|k| {
            let pose = hers.sample(&rig.skeleton, hers.info.duration * k as f32 / 8.0);
            let low = rig
                .skeleton
                .model_matrices(&pose)
                .iter()
                .map(|m| m.w_axis.truncate())
                .min_by(|p, q| p.y.total_cmp(&q.y))?;
            let foot = at.transform_point3(low + origin);
            let (d, hit) =
                world
                    .physics
                    .cast_ray_vehicle(foot + Vec3::Y * 5.0, -Vec3::Y, 10.0, None)?;
            (hit == Some(id)).then_some(d - 5.0)
        })
        .collect();
    gaps.sort_by(f32::total_cmp);
    gaps.get(gaps.len() / 2).copied()
}

/// Hides the parts each newly seen vehicle's template starts in a state
/// that shows nothing (its `OSMStateParameter`s): the soft-top jeep's gun
/// mount, the gun jeeps' canvas top. Vehicles are known by label, which
/// is their template's name when they have one.
fn dress(
    game: &mut Game,
    dressed: &mut std::collections::HashSet<(usize, u32)>,
    clips: &ClipTimes,
) {
    let scene = &mut game.scene;
    let Some(source) = scene.source.as_mut() else {
        return;
    };
    for (i, v) in scene.vehicles.iter_mut().enumerate() {
        if !dressed.insert((i, v.spec.model)) {
            continue;
        }
        let Some(parts) = clips.parts.get(&v.spec.label.to_ascii_lowercase()) else {
            continue;
        };
        let Ok(data) = source.model(v.spec.model) else {
            continue;
        };
        let Ok(m) = data.parse() else { continue };
        let Some(states) = &m.states else { continue };
        let mut off = vec![false; m.nodes.len()];
        for &(part, state) in parts {
            let Some(machine) = states.machines.iter().find(|x| {
                x.node
                    .and_then(|n| m.nodes.get(usize::from(n)))
                    .is_some_and(|n| n.name_hash == part)
            }) else {
                continue;
            };
            let shows = machine
                .states
                .iter()
                .find(|x| x.0 == state)
                .is_some_and(|x| x.1.iter().any(|c| c.1));
            if shows {
                continue;
            }
            // The part and everything under it.
            let Some(top) = machine.node else { continue };
            for (k, o) in off.iter_mut().enumerate() {
                let mut at = Some(k as u16);
                while let Some(n) = at {
                    if n == top {
                        *o = true;
                        break;
                    }
                    at = m.nodes.get(usize::from(n)).and_then(|x| x.parent);
                }
            }
        }
        if off.contains(&true) {
            eprintln!(
                "parts: the {} hides {} nodes ({parts:x?})",
                v.spec.label,
                off.iter().filter(|&&o| o).count()
            );
            v.model.hide(&off);
        }
    }
}

/// The driver's seat of vehicle `i`: its template (the first by name of
/// those with its model and an animation set), that template's
/// `seat_driver` (else first) `SeatLink` and the hardpoint it names, else
/// the model's driver's seat marker; and whether she is seen there
/// ([`Seat::shown`]: not when the vehicle's entrance is a `DriverHatch`).
/// `None` (she is not drawn) without a template with
/// an animation set, a seated clip or a place for the seat. Each says
/// why in the log.
///
/// With `wanted` (a rider's seat by name hash) that seat's own `SeatLink`
/// and hardpoint instead, with no stand-in: a seat the template doesn't
/// link, or whose hardpoint the model lacks, is `None`. A rider seen there
/// unless it is the driver's seat under a `DriverHatch`.
fn find_seat(
    game: &mut Game,
    points: &mut HashMap<(u32, u32), Option<(Vec3, Quat)>>,
    clips: &ClipTimes,
    i: usize,
    wanted: Option<u32>,
) -> Option<Seat> {
    let scene = &mut game.scene;
    let v = scene.vehicles.get(i)?;
    let (model, marker) = (v.spec.model, v.spec.seat);
    let label = v.spec.label.to_ascii_lowercase();
    // From the 360 code: an enclosed seat (`IsRiderInvisible`, an APC's)
    // hides its rider ([`m2_engine::seats::VehicleSeats::hides_rider`]).
    let invisible = (v.spec.seating.as_deref()).is_some_and(|s| s.hides_rider(wanted));
    let db = &scene.world.as_ref()?.index.template_db;
    // Its own template when its label names one (`M151 Softtop (GR)`),
    // else one with seats before one without (`M151 (Base)` has none).
    let of_model: Vec<(String, u32)> = db
        .infos
        .iter()
        .filter(|(_, info)| info.model == Some(model))
        .filter_map(|(&id, _)| Some((db.names.get(&id)?.to_ascii_lowercase(), id)))
        .collect();
    let mut names: Vec<&(String, u32)> = of_model
        .iter()
        .filter(|(name, _)| clips.sets.contains_key(name))
        .collect();
    names.sort_by_key(|(n, id)| (*n != label, !clips.seats.contains_key(n), n.clone(), *id));
    let Some((name, id)) = names.first().map(|e| (&e.0, e.1)) else {
        eprintln!("seat: {label}: no template of its model has a VehicleAnimationSet: not drawn");
        return None;
    };
    let set = clips.sets[name];
    let driver = m2_assets::name_hash("seat_driver");
    let links = clips.seats.get(name.as_str());
    let link = match wanted {
        Some(seat) => links.and_then(|l| l.iter().find(|s| s.0 == seat)),
        None => links.and_then(|l| l.iter().find(|s| s.0 == driver).or(l.first())),
    };
    if let (Some(seat), None) = (wanted, link) {
        eprintln!("seat: {name}: no SeatLink for seat {seat:08x}: its rider is not drawn");
        return None;
    }
    let marker = marker.filter(|_| wanted.is_none_or(|w| w == driver));
    let hardpoint = link
        .and_then(|l| l.1)
        .and_then(|h| point(points, scene.source.as_mut(), model, h));
    eprintln!("seat: {name} link {link:x?} hardpoint {hardpoint:?} marker {marker:?}");
    // How the hardpoint's node is turned in the model (for the clips'
    // frame): its axes' headings.
    if let (Some(h), Some(src)) = (link.and_then(|l| l.1), scene.source.as_mut())
        && let Ok(data) = src.model(model)
        && let Ok(m) = data.parse()
        && let Some(k) = m.nodes.iter().position(|n| n.name_hash == h)
        && let Some(to) = m.node_to_model(k as u16)
    {
        let z = to.transform_vector3(Vec3::Z);
        let x = to.transform_vector3(Vec3::X);
        eprintln!(
            "seat: {name}: hardpoint {h:08x} turned: z to {:.2?}, x to {:.2?}",
            z.to_array(),
            x.to_array()
        );
    }
    // Every SeatLink record of the template whole: which field (if any)
    // says the seat is enclosed is not known yet.
    for (k, row) in clips
        .seat_fields
        .get(name.as_str())
        .into_iter()
        .flatten()
        .enumerate()
    {
        let cells: Vec<String> = row
            .iter()
            .map(|&(field, word)| match clips.seat_templates.get(&word) {
                Some(t) => format!("{field:08x}={word:08x} ({t})"),
                None => format!("{field:08x}={word:08x}"),
            })
            .collect();
        eprintln!("seat: {name}: SeatLink {k}: {}", cells.join(", "));
    }
    // The tables' clip for the seat, and the row of the vehicle table
    // that gives it (the vehicle's own, its class's, or one for any).
    // The seat's own row first; one the seat-less query finds when that
    // gives no clip (a seat's row whose Animation is any).
    let Some(((clip, row), vehicles)) = clips.tables.as_ref().and_then(|(actions, vehicles)| {
        let seat = link.map(|l| l.0);
        let row = |seat| {
            animation_table::seat_clip_row(actions, vehicles, "InVehicle", "Idle", set, seat)
        };
        Some((row(seat).or_else(|| row(None))?, vehicles))
    }) else {
        eprintln!("seat: {name}: the tables give its seat no InVehicle Idle clip: not drawn");
        return None;
    };
    let cell = |column: &str| match vehicles.column(column).and_then(|c| vehicles.cell(row, c)) {
        Some(animation_table::ANY) => "any".to_owned(),
        Some(v) => format!("{v:08x}"),
        None => "-".to_owned(),
    };
    eprintln!(
        "seat: {name}: clip {clip:08x} from the vehicle table's row {row} (class {}, vehicle {}, seat {}; set {:08x?})",
        cell("VehicleClass"),
        cell("VehicleName"),
        cell("SeatName"),
        [set.0, set.1],
    );
    let Some((at, turn)) = hardpoint.or(marker.map(|m| (m, Quat::IDENTITY))) else {
        eprintln!("seat: {name}: no hardpoint or seat marker for the seat: not drawn");
        return None;
    };
    // The seat's steering clips, found as its Idle is, where the vehicle
    // table's row names the vehicle or its class (the catch-all's clip is
    // no steering one: the seats example finds 536 seat rows of their own
    // or their class's for each steering action, the rest on row 1).
    let steer = STEER_ACTIONS.map(|action| seat_action_clip(clips, link.map(|l| l.0), set, action));
    eprintln!("seat: {name}: steering clips {steer:08x?} ({STEER_ACTIONS:?})");
    // A sweeping seat's SteerSweep clip, where the vehicle table names it.
    let kind = scene.vehicles[i].spec.kind.clone();
    let sweep = sweeps(&kind, set)
        .then(|| seat_action_clip(clips, link.map(|l| l.0), set, "SteerSweep"))
        .flatten();
    let death = DEATH_ACTIONS.map(|action| seat_action_clip(clips, link.map(|l| l.0), set, action));
    eprintln!("seat: {name}: death clips {death:08x?} ({DEATH_ACTIONS:?})");
    if sweeps(&kind, set) {
        eprintln!("seat: {name}: sweeps its wheel (SteerSweep clip {sweep:08x?})");
    }
    // The data's rule (the hijack scripts hiding her, which
    // [`Hijacks::seat`] takes, go over it): a driver got in through a
    // `DriverHatch` entrance is inside, out of sight. The PC footage of
    // the AMX30 shows her on top only while climbing in, hidden while
    // driving. Its own template's entrances, else those of another
    // template of its model.
    let hatch_point = m2_assets::name_hash("DriverHatch");
    let entrances = db
        .entrance_points
        .get(&id)
        .map(|p| (name.as_str(), p))
        .or_else(|| {
            of_model
                .iter()
                .find_map(|(n, t)| Some((n.as_str(), db.entrance_points.get(t)?)))
        });
    let hatch = entrances.is_some_and(|(_, p)| p.contains(&hatch_point))
        && link.is_none_or(|l| l.0 == driver);
    eprintln!(
        "seat: {name}: entrances {}: {}",
        entrances.map_or_else(
            || "none".to_owned(),
            |(of, p)| format!("{p:08x?} (of {of})")
        ),
        match (invisible, hatch) {
            (true, _) => "IsRiderInvisible: the rider is not drawn while seated",
            (false, true) => "a DriverHatch: inside, she is not drawn while seated",
            (false, false) => "no DriverHatch: she is drawn there",
        }
    );
    let aims = seat_aims(clips, link.map(|l| l.0), set);
    if let Some(a) = aims {
        eprintln!("seat: {name}: a seat idle sub-graph seat, clips {a:08x?}");
    }
    Some(Seat {
        clip,
        at,
        turn,
        shown: !(hatch || invisible),
        set,
        steer,
        sweep,
        death,
        aims,
    })
}

/// The seat `seat` (name hash) of a prop of model `model` and template
/// `template` (id), as [`find_seat`] finds a vehicle's: the template's
/// `SeatLink` for it gives the hardpoint on the model, its
/// `VehicleAnimationSet` the tables' `InVehicle` `Idle` clip. Always
/// shown (no entrances to hide it).
fn find_prop_seat(
    game: &mut Game,
    points: &mut HashMap<(u32, u32), Option<(Vec3, Quat)>>,
    clips: &ClipTimes,
    model: u32,
    template: u32,
    seat: u32,
) -> Option<Seat> {
    let scene = &mut game.scene;
    let db = &scene.world.as_ref()?.index.template_db;
    let name = db
        .names
        .get(&template)
        .or_else(|| db.names.get(&(template ^ 0x8000_0000)))?
        .to_ascii_lowercase();
    let Some(&set) = clips.sets.get(&name) else {
        eprintln!("seat: prop {name}: no VehicleAnimationSet: its rider is not drawn");
        return None;
    };
    let Some(&(_, hardpoint)) = clips
        .seats
        .get(&name)
        .and_then(|l| l.iter().find(|s| s.0 == seat))
    else {
        eprintln!("seat: prop {name}: no SeatLink for seat {seat:08x}: its rider is not drawn");
        return None;
    };
    let at = hardpoint.and_then(|h| point(points, scene.source.as_mut(), model, h));
    let clip = clips.tables.as_ref().and_then(|(actions, vehicles)| {
        let row = |seat| {
            animation_table::seat_clip_row(actions, vehicles, "InVehicle", "Idle", set, seat)
        };
        row(Some(seat)).or_else(|| row(None)).map(|(clip, _)| clip)
    });
    eprintln!(
        "seat: prop {name}: seat {seat:08x} hardpoint {hardpoint:08x?} at {at:?}, clip {clip:08x?}"
    );
    let aims = seat_aims(clips, Some(seat), set);
    if let Some(a) = aims {
        eprintln!("seat: prop {name}: a seat idle sub-graph seat, clips {a:08x?}");
    }
    let (at, turn) = at?;
    Some(Seat {
        clip: clip?,
        at,
        turn,
        shown: true,
        set,
        steer: [None; 4],
        sweep: None,
        death: [None; 2],
        aims,
    })
}

/// Logs where someone sat on a prop is in its space: their seat, pelvis
/// and hands, and the prop's node nearest their hands (a mounted gun's
/// grips, were they on them). Play of 2026-12-24: a gunner stood a metre
/// behind his gun; why is not known.
fn log_prop_rider(
    game: &mut Game,
    model: u32,
    rig: &crate::scene::Rig,
    frame: Mat4,
    seat: Seat,
    who: &str,
) {
    let posed = rig.posed().0;
    let at = |i: usize| frame.transform_point3(posed[i].w_axis.truncate());
    let hands = crate::combat::hands(&rig.skeleton).map(|(r, l)| (at(r) + at(l)) * 0.5);
    let nearest = hands
        .zip(game.scene.source.as_mut())
        .and_then(|(h, source)| {
            nodes(source, model)
                .into_iter()
                .map(|(name, p)| (name, p, p.distance(h)))
                .min_by(|a, b| a.2.total_cmp(&b.2))
        });
    eprintln!(
        "rider: {who} on prop model {model:08x}: seat {:.2?}, pelvis {:.2?}, hands {hands:.2?}, nearest node {nearest:08x?} (the prop's space, at rest)",
        seat.at,
        rig.skeleton.pelvis().map(at),
    );
}

/// Where her seated loop (clip `clip`, an index into her rig's clips)
/// has its root now from the clip's origin, flat. The animator pins every
/// clip's pelvis over her model's origin, as a walk's must be; the seated
/// loops are cut with their origin on the seat (the viewer's, checked by
/// eye on the HMMWV, played them so), so the root goes back where the
/// clip has it, as [`Hijacks::place`] puts a hijack clip's.
fn seat_offset(rig: &crate::scene::Rig, clip: usize) -> Vec3 {
    let Some(c) = rig.clips.get(clip) else {
        return Vec3::ZERO;
    };
    let t = rig
        .animator
        .current()
        .filter(|cur| cur.0 == clip)
        .map_or(0.0, |cur| cur.1);
    let pose = c.sample_looped(&rig.skeleton, t);
    pose.0.get(rig.skeleton.root()).map_or(Vec3::ZERO, |l| {
        Vec3::new(
            l.translation.x - c.info.pin.x,
            0.0,
            l.translation.z - c.info.pin.y,
        )
    })
}

/// [`seat_offset`] at the start of clip `clip`.
fn clip_start_offset(rig: &crate::scene::Rig, clip: usize) -> Vec3 {
    let Some(c) = rig.clips.get(clip) else {
        return Vec3::ZERO;
    };
    let pose = c.sample_looped(&rig.skeleton, 0.0);
    pose.0.get(rig.skeleton.root()).map_or(Vec3::ZERO, |l| {
        Vec3::new(
            l.translation.x - c.info.pin.x,
            0.0,
            l.translation.z - c.info.pin.y,
        )
    })
}

/// Clip `hash` on her rig (read from the archive the first time): its
/// index in her rig's clips.
/// Her rig's indices of a seat idle's clips ([`bind`]): all the aim and
/// step clips, or `None`; each layer clip where it binds.
fn bind_seat_idle(game: &mut Game, a: SeatAims) -> Option<SeatIdleClips> {
    let [x, y, z] = a.aims.map(|c| bind(game, c));
    let [s0, s1] = a.steps.map(|c| bind(game, c));
    Some(SeatIdleClips {
        aims: [x?, y?, z?],
        steps: [s0?, s1?],
        layers: a.layers.map(|l| l.and_then(|c| bind(game, c))),
    })
}

fn bind(game: &mut Game, hash: u32) -> Option<usize> {
    let index = match game
        .scene
        .player
        .as_ref()?
        .model
        .as_ref()?
        .1
        .clips
        .iter()
        .position(|c| c.hash == hash)
    {
        Some(i) => i,
        None => {
            let clip = load(game, hash)?;
            let (_, rig) = game.scene.player.as_mut()?.model.as_mut()?;
            let bound = m2_engine::BoundClip::bind(hash, clip, &rig.skeleton)?;
            let clips = std::sync::Arc::make_mut(&mut rig.clips);
            clips.push(bound);
            clips.len() - 1
        }
    };
    Some(index)
}

/// Which way `SteerSweep` clip `clip` turns her hands
/// ([`crate::bars::hands_turn`]), measured once and kept in `turns`.
fn sweep_turn(turns: &mut HashMap<u32, Option<f32>>, game: &mut Game, clip: u32) -> Option<f32> {
    if let Some(&turn) = turns.get(&clip) {
        return turn;
    }
    let index = bind(game, clip)?;
    let (_, rig) = game.scene.player.as_ref()?.model.as_ref()?;
    let turn = crate::bars::hands_turn(&rig.skeleton, &rig.clips[index]);
    turns.insert(clip, turn);
    turn
}

/// A rider's seat clip on the skeleton of their kind (`role`, for the
/// log): every track on a bone, else (people's skeletons differ from the
/// heroes' in a few bones, as [`m2_engine::BoundClip::rebind`] has it)
/// most of them, the rest left out.
fn bind_rider(
    hash: u32,
    clip: Clip,
    skeleton: &m2_engine::Skeleton,
    role: &str,
) -> Option<m2_engine::BoundClip> {
    let (found, tracks) = m2_engine::BoundClip::tracks_found(&clip, skeleton);
    let bound = m2_engine::BoundClip::bind(hash, clip.clone(), skeleton)
        .or_else(|| m2_engine::BoundClip::bind_family(hash, clip, skeleton));
    if found < tracks {
        let how = if bound.is_some() {
            "bound without the rest"
        } else {
            "not bound"
        };
        eprintln!("rider: clip {hash:08x} on {role}: {found} of {tracks} tracks on a bone: {how}");
    }
    bound
}

/// Plays clip `hash` on her once for the script's `action` (its name
/// hash, which sets the blend: the hijack actions snap); its index in her
/// rig's clips.
fn play(game: &mut Game, hash: u32, action: u32) -> Option<usize> {
    let index = bind(game, hash)?;
    let (_, rig) = game.scene.player.as_mut()?.model.as_mut()?;
    rig.animator.play_action(index, true, action);
    Some(index)
}

/// A seat's name hash: the name the population table gives
/// ([`m2_engine::population::seat_name`]), or its hash when that name is
/// unknown and so written in hex.
pub(crate) fn seat_hash(seat: &str) -> u32 {
    if seat.len() == 8
        && let Ok(h) = u32::from_str_radix(seat, 16)
    {
        return h;
    }
    m2_assets::name_hash(seat)
}

/// The template of whoever drives (the rider of the seat named for the
/// driver, `seat_driver`): the one a hijack throws out.
fn driver(crew: &[(String, String)]) -> Option<String> {
    crew.iter()
        .find(|(seat, _)| seat.to_ascii_lowercase().contains("driver"))
        .map(|(_, who)| who.clone())
}

/// Drops pad presses nothing waits on.
fn drain(input: &mut Input) {
    for (action, _) in &PAD[..4] {
        input.take_pressed(*action);
    }
}

/// The hijackable templates by model: of a model's several templates,
/// the first by name.
fn hijackable(db: &m2_engine::Templates) -> HashMap<u32, (String, Vec<HijackEntrance>)> {
    let mut named: Vec<(String, u32, Vec<HijackEntrance>)> = db
        .hijack
        .iter()
        .filter_map(|(&id, e)| {
            let (name, info) = db.by_id(id)?;
            Some((name.to_owned(), info.model?, e.clone()))
        })
        .collect();
    named.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = HashMap::new();
    for (name, model, e) in named {
        out.entry(model).or_insert((name, e));
    }
    out
}

/// A model's hardpoint (a node, by name hash): where it is and how it is
/// turned, model space; read once.
fn point(
    cache: &mut HashMap<(u32, u32), Option<(Vec3, Quat)>>,
    source: Option<&mut m2_engine::AssetSource<BufReader<File>>>,
    model: u32,
    name: u32,
) -> Option<(Vec3, Quat)> {
    if let Some(&p) = cache.get(&(model, name)) {
        return p;
    }
    let source = source?;
    let p = source.model(model).ok().and_then(|data| {
        let m = data.parse().ok()?;
        hardpoint_place(&m, name)
    });
    cache.insert((model, name), p);
    p
}

/// Every node of a model, by name hash, with where it is (model space).
/// The model space from the parent of `model`'s node named `node`.
fn parent_to_model(
    source: &mut m2_engine::AssetSource<BufReader<File>>,
    model: u32,
    node: u32,
) -> Option<Mat4> {
    let data = source.model(model).ok()?;
    let m = data.parse().ok()?;
    let n = m.nodes.iter().find(|n| n.name_hash == node)?;
    m.node_to_model(n.parent?)
}

pub(crate) fn nodes(
    source: &mut m2_engine::AssetSource<BufReader<File>>,
    model: u32,
) -> Vec<(u32, Vec3)> {
    node_frames(source, model)
        .into_iter()
        .map(|(name, to_model)| (name, to_model.w_axis.truncate()))
        .collect()
}

/// Each node of `model`: name hash, and its transform in the model.
pub(crate) fn node_frames(
    source: &mut m2_engine::AssetSource<BufReader<File>>,
    model: u32,
) -> Vec<(u32, Mat4)> {
    let Ok(data) = source.model(model) else {
        return Vec::new();
    };
    let Ok(m) = data.parse() else {
        return Vec::new();
    };
    (0..m.nodes.len())
        .filter_map(|i| {
            let to_model = m.node_to_model(i as u16)?;
            Some((m.nodes[i].name_hash, to_model))
        })
        .collect()
}

trait Flat {
    fn truncate_y(self) -> m2_math::glam::Vec2;
}

impl Flat for Vec3 {
    fn truncate_y(self) -> m2_math::glam::Vec2 {
        m2_math::glam::Vec2::new(self.x, self.z)
    }
}

/// Door `door` of vehicle `i` is sent the open (or shut) message: it
/// starts to swing from where it stands, or as the vehicle was made if it
/// has not swung yet ([`Swing::new`]).
fn request_door(
    doors: &mut HashMap<(usize, u32), (Door, Swing)>,
    i: usize,
    door: Door,
    open: bool,
) {
    let swing = &mut doors
        .entry((i, door.name))
        .or_insert_with(|| (door, Swing::new(&door)))
        .1;
    if open {
        swing.open();
    } else {
        swing.close();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    // `Vehicle.OpenDoor(target, "pivot")` (PmcCon033's targets pop up):
    // the door swings open over its `TimeToOpen` and stays; `CloseDoor`
    // swings it shut again, and then it is let go.
    #[test]
    fn a_door_the_scripts_open_swings_open_and_shut_again() {
        let door = Door {
            name: m2_assets::name_hash("pivot"),
            kind: 0,
            bone: 1,
            axis: Vec3::X,
            open_angle: 90f32.to_radians(),
            time_to_open: 0.5,
            time_to_close: 0.5,
            start_open: false,
        };
        let mut doors = HashMap::new();
        request_door(&mut doors, 3, door, true);
        let tick = |doors: &mut HashMap<(usize, u32), (Door, Swing)>, secs: f32| {
            for _ in 0..(secs * 60.0) as usize {
                for (d, s) in doors.values_mut() {
                    s.tick(d, 1.0 / 60.0);
                }
            }
        };
        tick(&mut doors, 1.0);
        let (d, s) = doors[&(3, door.name)];
        assert!((s.angle(&d) - 90f32.to_radians()).abs() < 1e-3, "open");
        request_door(&mut doors, 3, door, false);
        tick(&mut doors, 1.0);
        assert!(doors[&(3, door.name)].1.is_shut());
    }

    use super::*;

    /// The driver's steer picks the 360's steering action: straight within
    /// a tenth, 45 degrees up to 0.8, 90 past it, left for positive.
    #[test]
    fn boats_and_some_cars_sweep_their_wheel() {
        assert!(sweeps("boat", (SWEEP_BOAT_CLASS, 0)));
        assert!(sweeps("boat", (1, 0xCDB2_EC38)));
        assert!(!sweeps("boat", (SWEEP_CAR_CLASS, 2)));
        assert!(sweeps("car", (SWEEP_CAR_CLASS, 2)));
        assert!(!sweeps("car", (SWEEP_BOAT_CLASS, 2)));
        assert!(!sweeps("tank", (SWEEP_CAR_CLASS, 2)));
        assert_eq!(sweep_weight(0.0), 0.5);
        assert_eq!(sweep_weight(1.0), 1.0);
        assert_eq!(sweep_weight(-2.0), 0.0);
        assert!((sweep_weight(-0.5) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn the_steer_picks_its_band() {
        assert_eq!(steer_band(0.0), None);
        assert_eq!(steer_band(0.1), None);
        assert_eq!(steer_band(-0.1), None);
        assert_eq!(steer_band(0.5), Some(0));
        assert_eq!(steer_band(0.8), Some(0));
        assert_eq!(steer_band(1.0), Some(1));
        assert_eq!(steer_band(-0.5), Some(2));
        assert_eq!(steer_band(-0.8), Some(2));
        assert_eq!(steer_band(-1.0), Some(3));
        assert_eq!(STEER_ACTIONS[steer_band(0.9).unwrap()], "SteerLeft90");
        assert_eq!(STEER_ACTIONS[steer_band(-0.3).unwrap()], "SteerRight45");
    }

    /// Killed seated she plays the seat's Die once, then holds its Dead
    /// (the state table's InVehicle Die -> Complete -> Dead); a missing
    /// clip leaves the other, and with neither nothing changes.
    #[test]
    fn a_seated_death_plays_die_then_dead() {
        assert_eq!(DEATH_ACTIONS, ["Die", "Dead"]);
        assert_eq!(seated_death(Some(2.0), true, 0.0), Some((0, true)));
        assert_eq!(seated_death(Some(2.0), true, 1.99), Some((0, true)));
        assert_eq!(seated_death(Some(2.0), true, 2.0), Some((1, false)));
        assert_eq!(seated_death(Some(2.0), true, 9.0), Some((1, false)));
        // No Dead clip: the Die holds its last frame.
        assert_eq!(seated_death(Some(2.0), false, 9.0), Some((0, true)));
        // No Die clip: the Dead from the start.
        assert_eq!(seated_death(None, true, 0.0), Some((1, false)));
        assert_eq!(seated_death(None, false, 0.0), None);
    }

    fn ready() -> Hijacks {
        let mission = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        let clips = ClipTimes::default();
        Hijacks::with(State::Ready(Box::new(Loaded { mission, clips })), None)
    }

    /// A game with a world, in it a jeep with a driver's seat (0,
    /// `SeatDieAction` 0) and a gunner's (1), a `VZ Soldier` in each, whose
    /// rifle is a pickup.
    fn crewed_jeep() -> Game {
        use m2_engine::seats::{DieAction, Seat as SeatRecord, VehicleSeats};
        let mut game = Play::new(&[]).game;
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        let (soldier, rifle, grenade) = (1u32, 2u32, 3u32);
        for (id, name) in [
            (soldier, "VZ Soldier"),
            (rifle, "Rifle"),
            (grenade, "Grenade"),
        ] {
            db.names.insert(id, name.to_owned());
        }
        db.leavings.soldiers.insert(soldier);
        db.equipment.insert(soldier, vec![grenade, rifle]);
        db.primaries.insert(soldier, rifle);
        for id in [rifle, grenade] {
            let info = m2_engine::pickup::PickupInfo {
                kind: m2_engine::pickup::EQUIPMENT,
                radius: 1.5,
                ammo: None,
                rounds: 0,
                gives: Vec::new(),
                walked: Vec::new(),
                heals: 0,
                icon: None,
                effect: None,
            };
            db.leavings.pickups.insert(id, info);
        }
        let mut world = m2_engine::World::by_hand(index).unwrap();
        world.physics = crate::npc::tests::ground();
        let seat = |name: &str, die_action| SeatRecord {
            name: m2_assets::name_hash(name),
            hardpoint: None,
            driver: name == "seat_driver",
            gunner: name != "seat_driver",
            hijackable: true,
            player_use: true,
            toss_speed: 0.0,
            min_ditch_speed: 0.0,
            die_action,
            rows: Vec::new(),
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        let spec = crate::npc::tests::tank(Default::default()).with_seating(Some(
            std::sync::Arc::new(VehicleSeats {
                seats: vec![
                    seat("seat_driver", DieAction::AnimThenDisappear),
                    seat("seat_gunner", DieAction::AnimThenRagdoll),
                ],
                ..Default::default()
            }),
        ));
        let id = (world.physics).add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut v = crate::traffic::tests::parked(spec, id, 0x50);
        let who = "VZ Soldier".to_owned();
        v.crew = vec![
            ("seat_driver".to_owned(), who.clone()),
            ("seat_gunner".to_owned(), who),
        ];
        game.scene.vehicles = vec![v];
        game.scene.world = Some(world);
        let kind = crate::npc::tests::kind("vz_hum_soldier", false);
        let rig = kind.rig.clone();
        game.scene.people.add_kind(kind);
        for (name, x) in [("seat_driver", 0.5), ("seat_gunner", -0.5)] {
            game.scene.riders.push(Rider {
                vehicle: 0,
                prop: None,
                guid: None,
                seat: m2_assets::name_hash(name),
                kind: 0,
                rig: rig.clone(),
                outfit: Vec::new(),
                frame: Mat4::from_translation(Vec3::new(x, 1.0, 0.0)),
                body: m2_engine::weapons::SeatedBody::READ,
                seat_idle: None,
            });
        }
        game
    }

    // Play test: soldiers shot out of a jeep vanished without a body, and
    // none dropped his gun. The gunner's seat leaves his body
    // (`SeatDieAction` 1, 0x82287EC0), the driver's (0) does not, and each
    // drops the gun in his hands and nothing else (0x82280FF8).
    #[test]
    fn a_jeeps_crew_shot_in_their_seats_drop_their_guns_and_the_gunner_his_body() {
        for (seat, bodies) in [("seat_driver", 0), ("seat_gunner", 1)] {
            let mut game = crewed_jeep();
            let hash = m2_assets::name_hash(seat);
            game.combat.rider_kills.push((0, hash));
            ready().seat(&mut game, 1.0 / 60.0);
            let v = &game.scene.vehicles[0];
            assert!(v.crew.iter().all(|(s, _)| s != seat) && v.crew.len() == 1);
            assert_eq!(game.scene.people.npcs.len(), bodies, "{seat}");
            assert!(game.scene.people.npcs.iter().all(|n| !n.alive));
            assert!(
                game.scene.dying_riders.is_empty(),
                "no clip here: over at once"
            );
            game.step(Default::default(), 1.0 / 60.0);
            let guns: Vec<_> = game.scene.flights.pickups().to_vec();
            assert_eq!(guns.len(), 1, "{seat}: {guns:?}");
            assert_eq!(guns[0].what.template, 2, "his rifle, not his grenade");
            // On the ground at his side of the hull, within her reach.
            let (at, hull) = (guns[0].at, v_hull(&game));
            assert!(at.y < 0.3 && at.x.abs() > hull.1.x && at.x.abs() < hull.1.x + 1.0);
            assert_eq!(at.x > 0.0, seat == "seat_driver");
        }
    }

    // A round that kills the pilot of a pursuit's helicopter in his seat
    // ends its fire and its flight: his mind alone did both (0x822B1250).
    #[test]
    fn a_pursuit_helicopters_pilot_shot_in_the_seat_fires_no_more() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = crewed_jeep();
        let from = Vec3::new(0.0, 60.0, 150.0);
        let entity = (game.gunships).send("Vza", "Alouette3".into(), from, Vec3::ZERO);
        let world = game.scene.world.as_mut().unwrap();
        let v = &mut game.scene.vehicles[0];
        world.physics.remove_vehicle(v.id.take().unwrap());
        let armed = crate::combat::tests::gunship(0.0).spec;
        v.spec.armed = armed.armed;
        (v.spec.kind, v.spec.tracked) = (armed.kind, false);
        v.spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        (v.guid, v.spot) = (None, Some((entity, from, 0.0)));
        let run = |game: &mut Game, ticks: usize| {
            let mut shots = 0;
            for _ in 0..ticks {
                game.combat.hp = game.combat.max_hp;
                game.step(Default::default(), DT);
                shots += game.gunships.shots.len();
            }
            let id = game.scene.vehicles[0].id.expect("in play");
            let physics = &game.scene.world.as_ref().unwrap().physics;
            (shots, physics.vehicle_transform(id).unwrap().w_axis.y)
        };
        let (shots, up) = run(&mut game, 900);
        assert!(shots > 0, "it never fired");
        let pilot = m2_assets::name_hash("seat_driver");
        game.combat.rider_kills.push((0, pilot));
        ready().seat(&mut game, DT);
        let (shots, now) = run(&mut game, 240);
        assert_eq!(shots, 0, "nobody is at its guns");
        assert!(now < up - 2.0, "from {up} m to {now}");
    }

    // The crew of a destroyed vehicle are put out at their seats' exits and
    // die there (0x822A5D98), whatever their seats leave: a body and a gun
    // each. The scripts' own rider is left to the mission, and with her at
    // the wheel the gunner beside her dies all the same.
    #[test]
    fn a_destroyed_jeeps_crew_die_outside_it_and_drop_their_guns() {
        for (scripts, hers) in [(false, false), (true, false), (false, true)] {
            let mut game = crewed_jeep();
            game.on_foot = true;
            if scripts {
                let seat = m2_assets::name_hash("seat_gunner");
                game.script_seats.insert((0x50, seat));
            }
            if hers {
                game.scene.vehicles[0].crew.remove(0);
                game.scene.player.as_mut().unwrap().driving = Some(0);
            }
            let theirs = 2 - usize::from(scripts || hers);
            game.scene.vehicles[0].guid = Some(0x50);
            game.combat.wreck_now(0);
            for _ in 0..4 {
                game.step(Default::default(), 1.0 / 60.0);
            }
            let v = &game.scene.vehicles[0];
            assert!(v.wrecked);
            assert_eq!(v.crew.len(), usize::from(scripts));
            let people = &game.scene.people.npcs;
            assert_eq!(people.len(), theirs);
            for n in people {
                let x = n.character.position.x.abs();
                assert!(!n.alive && x > v.spec.hull.1.x, "outside it: {x}");
            }
            let guns = game.scene.flights.pickups();
            assert_eq!(
                guns.iter().filter(|g| g.what.template == 2).count(),
                theirs,
                "{guns:?}"
            );
        }
    }

    // Every third dead soldier leaves the `Soldier` script's pickup, and
    // only those whose template runs it (`ObjectScript` 75e8c74d) count: the
    // civilians in a destroyed car neither leave one nor bring the next
    // soldier's nearer. Nor does one shot in the seat.
    #[test]
    fn a_destroyed_cars_civilians_are_no_soldiers_deaths() {
        const SMALL: u32 = 8;
        for (who, left) in [("Civ Casual (male)", 0), ("VZ Soldier", 1)] {
            let mut game = crewed_jeep();
            // Neither grenades nor health to be wished for instead.
            (game.combat.grenades, game.combat.hp) = (9, 100.0);
            let index = &mut game.scene.world.as_mut().unwrap().index;
            let db = &mut std::sync::Arc::get_mut(index).unwrap().template_db;
            db.names.insert(7, "Civ Casual (male)".to_owned());
            db.names.insert(SMALL, crate::drops::SMALL.to_owned());
            let info = db.leavings.pickups[&2].clone();
            db.leavings.pickups.insert(SMALL, info);
            game.on_foot = true;
            for c in &mut game.scene.vehicles[0].crew {
                c.1 = who.to_owned();
            }
            // One in a seat, then two outside the wreck: the third counts.
            let lies = Vec3::new(9.0, 0.0, 0.0);
            game.scene.seat_deaths.push((lies, who.to_owned(), true));
            game.combat.wreck_now(0);
            for _ in 0..4 {
                game.step(Default::default(), 1.0 / 60.0);
            }
            assert!(game.scene.vehicles[0].crew.is_empty(), "both died");
            let small = |game: &Game| {
                let lie = game.scene.flights.pickups().iter();
                lie.filter(|p| p.what.template == SMALL).count()
            };
            assert_eq!(small(&game), left, "{who}");
            // The next three soldiers' count starts where theirs left it.
            for n in 1..=3 {
                let next = (lies, "VZ Soldier".to_owned(), false);
                game.scene.seat_deaths.push(next);
                game.step(Default::default(), 1.0 / 60.0);
                assert_eq!(small(&game), left + n / 3, "{who}, soldier {n}");
            }
        }
    }

    // What a template's `SpawnOnDeath` names comes whatever the stance:
    // the 360 spawns it before it looks at the seat (0x82289F40).
    #[test]
    fn one_killed_in_a_seat_leaves_his_templates_pickup_too() {
        let mut game = crewed_jeep();
        let index = &mut game.scene.world.as_mut().unwrap().index;
        let db = &mut std::sync::Arc::get_mut(index).unwrap().template_db;
        db.leavings.spawns.insert(1, vec![3]);
        let driver = m2_assets::name_hash("seat_driver");
        game.combat.rider_kills.push((0, driver));
        ready().seat(&mut game, 1.0 / 60.0);
        game.step(Default::default(), 1.0 / 60.0);
        let mut left: Vec<_> = (game.scene.flights.pickups().iter())
            .map(|p| p.what.template)
            .collect();
        left.sort_unstable();
        assert_eq!(left, [2, 3]);
    }

    // An emplaced gun's gunner falls limp at once and drops his gun
    // (0x82280FF8), clear of the gun he manned.
    #[test]
    fn an_emplaced_guns_gunner_drops_his_gun_as_he_falls() {
        let mut game = crewed_jeep();
        let mut r = game.scene.riders.remove(1);
        (r.prop, r.guid) = (Some(0x90), Some(0x91));
        r.frame = Mat4::from_translation(Vec3::new(10.0, 0.0, 5.0));
        let crew = vec![("seat_gunner".to_owned(), 0x91, "VZ Soldier".to_owned())];
        game.scene.prop_crews = vec![(0x90, crew)];
        ready().gunner_falls(&mut game, 0x91, &r);
        assert_eq!(game.scene.people.npcs.len(), 1);
        assert!(!game.scene.people.npcs[0].alive);
        game.step(Default::default(), 1.0 / 60.0);
        let guns = game.scene.flights.pickups();
        assert_eq!(guns.len(), 1);
        assert_eq!(guns[0].what.template, 2);
        let behind = Vec3::new(10.0, 0.0, 5.0 - GUN_CLEAR);
        assert!(guns[0].at.distance(behind) < 0.2, "{}", guns[0].at);
    }

    fn v_hull(game: &Game) -> (Vec3, Vec3) {
        game.scene.vehicles[0].spec.hull
    }

    // A death's clip runs its length in the seat, then the body comes.
    #[test]
    fn a_seated_death_lasts_as_long_as_its_clip() {
        let mut game = crewed_jeep();
        let mut h = ready();
        game.combat
            .rider_kills
            .push((0, m2_assets::name_hash("seat_gunner")));
        for (i, seat) in std::mem::take(&mut game.combat.rider_kills) {
            h.rider_dies(&mut game, i, seat);
        }
        game.scene.dying_riders[0].left = 0.5;
        for _ in 0..4 {
            h.step_dying(&mut game, 0.1);
            assert!(game.scene.people.npcs.is_empty());
        }
        assert_eq!(game.scene.dying_riders.len(), 1, "still in the seat");
        h.step_dying(&mut game, 0.11);
        assert!(game.scene.dying_riders.is_empty());
        assert_eq!(game.scene.people.npcs.len(), 1);
    }

    /// The jeep that takes the slot of another of its model (a Retry's) is
    /// dressed for itself, with its doors shut and its riders' own looks
    /// (no archive here: nothing is dressed again, so what is left is the
    /// old one's).
    #[test]
    fn a_reused_slot_has_none_of_the_last_ones_doors_and_parts() {
        let mut game = Play::new(&[]).game;
        let mut h = ready();
        let model = game.scene.vehicles[0].spec.model;
        h.dressed.insert((0, model));
        h.rider_looks.insert((0, model, 1), vec![true]);
        h.told_bike = Some(0);
        let door = Door {
            name: 5,
            kind: 0,
            bone: 1,
            axis: Vec3::Y,
            open_angle: 1.0,
            time_to_open: 0.5,
            time_to_close: 0.5,
            start_open: false,
        };
        request_door(&mut h.doors, 0, door, true);
        h.seat(&mut game, 0.1);
        assert!(h.dressed.contains(&(0, model)) && !h.rider_looks.is_empty());
        assert_eq!(game.scene.vehicles[0].door_turns.len(), 1, "still its own");
        game.scene.vehicles[0].leave();
        game.scene.fill_slot_for_test(truck(0x51, &[]));
        h.seat(&mut game, 0.1);
        assert!(h.dressed.is_empty(), "to be dressed");
        assert!(game.scene.vehicles[0].door_turns.is_empty() && h.doors.is_empty());
        assert!(h.rider_looks.is_empty());
    }

    /// With the PDA open nobody is moved, and no door swings.
    #[test]
    fn hijacks_and_seats_wait_for_the_pda() {
        let mut game = Play::new(&[]).game;
        let mut h = ready();
        let door = Door {
            name: 5,
            kind: 0,
            bone: 1,
            axis: Vec3::Y,
            open_angle: 1.0,
            time_to_open: 0.5,
            time_to_close: 0.5,
            start_open: false,
        };
        request_door(&mut h.doors, 0, door, true);
        for (paused, turned) in [(true, 0), (false, 1)] {
            game.pda_paused = paused;
            crate::ridehijack::place_hijacks(&mut h, &mut game, 0.1);
            assert_eq!(game.scene.vehicles[0].door_turns.len(), turned);
        }
    }

    /// The vehicle a hijack plays on keeps its slot while it does.
    #[test]
    fn a_hijacked_vehicles_slot_is_given_to_no_other() {
        let mut game = Play::new(&[]).game;
        let mut h = ready();
        h.active = Some(under_way());
        h.tick(&mut game, &mut Input::default(), 0.0);
        game.scene.vehicles[0].leave();
        game.scene.fill_slot_for_test(truck(0x51, &[]));
        assert_eq!(game.scene.vehicles.len(), 2);
        h.active = None;
        h.tick(&mut game, &mut Input::default(), 0.0);
        game.scene.fill_slot_for_test(truck(0x52, &[]));
        assert_eq!(game.scene.vehicles.len(), 2);
    }

    /// A hijack under way of vehicle 0, by her (guid 1), its scripts' own
    /// commands to follow.
    fn under_way() -> Active {
        Active {
            vehicle: 0,
            hero: 1,
            set: None,
            actions: Vec::new(),
            held: Vec::new(),
            clip: None,
            aborted: false,
            pistol_parent: None,
            vehicle_clip: None,
            lift: None,
            first: None,
            shown: None,
            vehicle_guid: 80,
            crewman: 2,
            crew: "VZ Soldier".into(),
            hijackee: None,
            pending: None,
            roof: None,
            hatch: None,
            crew_loop: None,
            crew_idle: None,
            crew_first: None,
            crew_clips: 0,
            hatch_sought: false,
            entrance_at: None,
            crew_offset: None,
            lift_known: None,
            grips: Vec::new(),
            vehicle_nodes: None,
            vehicle_started: 0.0,
            camera: Default::default(),
        }
    }

    pub(crate) fn truck(guid: u32, crew: &[(&str, &str)]) -> crate::scene::ParkedVehicle {
        crate::scene::ParkedVehicle {
            spec: crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()),
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: Some(guid),
            spot: None,
            crew: crew
                .iter()
                .map(|&(s, w)| (s.to_owned(), w.to_owned()))
                .collect(),
            turret: 0.0,
            hijack_nodes: Vec::new(),
            door_turns: Vec::new(),
            gun: 0.0,
            aims: Vec::new(),
            rolled: 0.0,
            fake_wheels: None,
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
        }
    }

    /// A game with one crewed vehicle, a hijack of it under way, and what
    /// [`follow`] makes of the Lua `lines` its scripts run next.
    struct Play {
        game: Game,
        mission: Mission,
        active: Option<Active>,
    }

    impl Play {
        fn new(crew: &[(&str, &str)]) -> Self {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = Game::new(scene, camera);
            game.scene.player = Some(crate::player::Player::new(0.0, 0.0, 0.0, None));
            game.scene.vehicles.push(truck(0x50, crew));
            (game.scene.people).set_hostile(["Vza"].into_iter().collect());
            Self {
                game,
                mission: Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap(),
                active: Some(under_way()),
            }
        }

        fn run(&mut self, lines: &str) -> bool {
            self.mission.run(lines, "test").unwrap();
            let commands = self.mission.take_commands();
            follow(
                &mut self.active,
                &mut HashMap::new(),
                &ClipTimes::default(),
                &mut self.mission,
                commands,
                &mut self.game,
            )
        }

        /// A lethal round at her: the health she lost.
        fn shot(&mut self) -> f32 {
            let mut physics = m2_engine::Physics::new();
            let arsenal = crate::combat::Arsenal::default();
            let scene = &mut self.game.scene;
            let mut field = crate::combat::Field {
                physics: &mut physics,
                player: scene.player.as_mut().unwrap(),
                people: &mut scene.people,
                vehicles: &mut scene.vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            (self.game.combat).hurt_player_crushed(&mut field, 1.0e6, Vec3::X)
        }
    }

    // Play test of 2026-12-24 (Scorpion90): the hijack's scripts made her
    // invincible in their own host, the rounds hurt her all the same and
    // she died in it.
    #[test]
    fn nothing_hurts_her_while_the_hijack_holds_her_invincible() {
        let mut p = Play::new(&[]);
        assert!(p.run(
            r#"Object.SetInvincible(2, true, "Hijack")
               Object.SetInvincible(1, true, "Hijack")
               Object.SetInvincible(80, true, "Hijack")"#
        ));
        assert_eq!(p.shot(), 0.0);
        assert!(!p.game.scene.player.as_ref().unwrap().down);
        assert_eq!(p.game.combat.hijack_vehicle, Some(0));
        // The contract's scripts, in their host, let go of a hold of
        // theirs (survival mode's 3 s): the hijack's stands.
        p.game.combat.invincible = true;
        p.game.combat.invincible = false;
        assert_eq!(p.shot(), 0.0);
        // Theirs over, she can be hurt.
        assert!(p.run(
            r#"Object.SetInvincible(1, false, "Hijack")
               Object.SetInvincible(80, false, "Hijack")"#
        ));
        assert_eq!(p.game.combat.hijack_vehicle, None);
        assert!(p.shot() > 0.0);
        // A hold on something else isn't the vehicle's.
        assert!(p.run(r#"Object.SetInvincible(7, true, "Hijack")"#));
        assert_eq!(p.game.combat.hijack_vehicle, None);
    }

    #[test]
    fn a_hold_the_hijack_leaves_on_ends_with_it() {
        for end in ["HijackComplete", "HijackAbortDone"] {
            let mut p = Play::new(&[]);
            assert!(p.run(r#"Object.SetInvincible(1, true, "Hijack")"#));
            assert!(!p.run(&format!("Vehicle.{end}(1)")), "{end}: over");
            assert!(!p.game.combat.untouchable(), "{end}");
            // The next one's hold is told again.
            p.active = Some(under_way());
            assert!(p.run(r#"Object.SetInvincible(1, true, "Hijack")"#));
            assert!(p.game.combat.untouchable(), "{end}");
        }
    }

    // Play test of 2026-12-24 (OilCon002's bank truck): its VZ gunner sat
    // on in the back. A friend stays. One the scripts seated is left to the
    // mission, which knows who he is.
    #[test]
    fn a_hijack_puts_every_foe_out_of_the_vehicle() {
        let mut p = Play::new(&[
            ("seat_driver", "VZ Soldier"),
            ("47c8bcd3", "VZ Heavy (Light MG)"),
            ("seat_front_right", "OC Executive"),
            ("seat_rear", "VZ Officer"),
        ]);
        let rear = (0x50, seat_hash("seat_rear"));
        p.game.script_seats.insert(rear);
        assert!(!p.run("Vehicle.HijackComplete(1)"));
        let left: Vec<&str> = (p.game.scene.vehicles[0].crew.iter())
            .map(|c| c.1.as_str())
            .collect();
        assert_eq!(left, ["OC Executive", "VZ Officer"]);
        assert_eq!(p.game.taken, Some((0x50, vec![rear.1])));
        // Failed, all of them stay, the driver too.
        let mut p = Play::new(&[("seat_driver", "VZ Soldier"), ("47c8bcd3", "VZ Heavy")]);
        assert!(!p.run("Vehicle.HijackAbortDone(1)"));
        assert_eq!(p.game.scene.vehicles[0].crew.len(), 2);
    }

    // `Vehicle.StartTankHijackMotion` (0x82348020) holds the steering at
    // -0.2 until its stop (0x823480B8), or until the vehicle has its driver
    // again.
    #[test]
    fn the_scripts_steer_the_hijacked_vehicle_and_no_other() {
        let mut physics = m2_engine::Physics::new();
        let mut p = Play::new(&[]);
        let id = physics.add_vehicle(&p.game.scene.vehicles[0].spec, Vec3::ZERO, 0.0);
        p.game.scene.vehicles[0].id = Some(id);
        for end in [
            "Vehicle.StopTankHijackMotion(80)",
            "Vehicle.HijackAbort(1)",
            "Vehicle.HijackAbortDone(1)",
            "Vehicle.HijackComplete(1)",
        ] {
            p.active = Some(under_way());
            assert!(p.run("Vehicle.StartTankHijackMotion(81)"));
            assert_eq!(p.game.hijack_steer, None, "another vehicle");
            assert!(p.run("Vehicle.StartTankHijackMotion(80)"));
            assert_eq!(p.game.hijack_steer, Some((id, -0.2)));
            p.run(end);
            assert_eq!(p.game.hijack_steer, None, "{end}");
        }
    }

    /// Her entrance's door is there to open until it is torn off: then its
    /// panel is hidden, its bone never, and she gets in and out without the
    /// door's steps (0x8229DD28).
    #[test]
    fn she_opens_no_door_that_was_torn_off() {
        use m2_engine::seats::{Entrance, EntranceParams, VehicleSeats};
        const LEFT: u32 = 7;
        let mut p = Play::new(&[]);
        let h = hijacking(&mut p);
        let v = &mut p.game.scene.vehicles[0];
        crate::scene::tests::car_in_parts(v);
        v.spec.seating = Some(std::sync::Arc::new(VehicleSeats {
            entrances: vec![Entrance {
                name: 1,
                hardpoint: None,
                params: EntranceParams {
                    door: Some(LEFT),
                    ..Default::default()
                },
            }],
            doors: vec![Door {
                name: LEFT,
                kind: 0,
                bone: 104,
                axis: Vec3::Y,
                open_angle: 1.0,
                time_to_open: 0.5,
                time_to_close: 0.5,
                start_open: false,
            }],
            ..Default::default()
        }));
        let b = crate::boarding::Boarding::enter(0, None, Some(1));
        let cos = |p: &Play| h.boarding_door(&p.game, &b).map(|(d, s)| s.cos(&d));
        assert!(!h.torn_off(&p.game, &b));
        assert_eq!(Step::enter(cos(&p)), Step::OpenToEnter);
        assert_eq!(Step::exit(cos(&p)), Step::OpenToExit);
        let v = &mut p.game.scene.vehicles[0];
        let model = v.spec.damage.clone().unwrap();
        (v.parts.as_mut().unwrap()).send(&model, 1, crate::scene::tests::HURT);
        assert!(h.torn_off(&p.game, &b));
        assert_eq!(Step::enter(cos(&p)), Step::Enter);
        assert_eq!(Step::exit(cos(&p)), Step::Exit { door: false });
    }

    /// Scripts that end as `tankhijack` does (made up): thrown off, she is
    /// let go of (`HijackAbort`) and got up 2 s later, and nothing calls
    /// `HijackAbortDone`. `late` keeps a second failure waiting for hers.
    const NEVER_DONE: &str = r#"
        function Fail(self)
            Human.SetState(self._hijacker, "Upright", "MeleeKnockedDown")
            Vehicle.HijackAbort(self._hijacker)
            Event.Create(Event.TimerRelative, { 2 }, function(self)
                Human.SetState(self._hijacker, "Upright", "Idle")
            end, { self })
        end
        function Play(late)
            local self = { _hijacker = Player.GetLocalCharacter() }
            Vehicle.StartTankHijackMotion(80)
            Object.SetInvincible(self._hijacker, true, "Hijack")
            Human.SetState(self._hijacker, "InVehicle", "ActionHijackHijackerFailA")
            Event.Create(Event.HumanActionComplete, { self._hijacker }, Fail, { self })
            if late then
                Event.Create(Event.TimerRelative, { 6 }, Fail, { self })
            end
        end
    "#;

    /// The hijacks as they are with one under way, she its hijacker.
    fn hijacking(p: &mut Play) -> Hijacks {
        let nowhere = Install {
            root: "no such folder".into(),
            data: "no such folder".into(),
        };
        let mut h = Hijacks::start(&nowhere, None);
        let mission = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        mission.lua().load(NEVER_DONE).exec().unwrap();
        h.state = State::Ready(Box::new(Loaded {
            mission,
            clips: ClipTimes::default(),
        }));
        again(p, &mut h);
        h
    }

    /// The next hijack begins.
    fn again(p: &mut Play, h: &mut Hijacks) {
        let hero = scripts(h).world().borrow().player.unwrap();
        h.active = Some(Active {
            hero,
            ..under_way()
        });
        h.lag = 0.0;
        p.game.input_locked = true;
        p.game.scene.player.as_mut().unwrap().down = true;
    }

    fn scripts(h: &mut Hijacks) -> &mut Mission {
        match &mut h.state {
            State::Ready(l) => &mut l.mission,
            _ => panic!("no scripts"),
        }
    }

    /// Whether she has the pad back, once `seconds` more have passed.
    fn free_after(p: &mut Play, h: &mut Hijacks, seconds: f32) -> bool {
        for _ in 0..(seconds / STEP).round() as usize {
            h.tick(&mut p.game, &mut Input::default(), STEP);
        }
        let down = p.game.scene.player.as_ref().unwrap().down;
        assert_eq!(h.running(), p.game.input_locked);
        assert_eq!(h.running(), down);
        !down
    }

    // `tankhijack` calls `HijackAbort` (0x822A3758, which frees her by
    // itself) and never `HijackAbortDone`: she was stuck until a load.
    #[test]
    fn a_failed_hijack_that_never_says_it_is_done_gives_her_back() {
        let mut p = Play::new(&[("seat_driver", "VZ Soldier")]);
        let mut h = hijacking(&mut p);
        scripts(&mut h).run("Play(true)", "test").unwrap();
        // The fail clip (2 s, its length unknown), then 2 s down.
        assert!(!free_after(&mut p, &mut h, 3.5), "still down");
        assert!(h.active.as_ref().unwrap().aborted);
        assert!(p.game.combat.hijack_invincible);
        assert!(free_after(&mut p, &mut h, 1.0));
        assert!(!p.game.combat.hijack_invincible);
        assert_eq!(p.game.hijack_steer, None);
        assert_eq!(p.game.scene.player.as_ref().unwrap().driving, None);
        assert_eq!(p.game.scene.vehicles[0].crew.len(), 1, "he stays");
        // What the script still waited for doesn't break into the next.
        again(&mut p, &mut h);
        assert!(!free_after(&mut p, &mut h, 10.0));
        assert!(!h.active.as_ref().unwrap().aborted);
    }

    // As `MrxActionHijack` fails: done when it says so, however long after.
    #[test]
    fn a_failed_hijack_that_says_it_is_done_waits_for_that() {
        let mut p = Play::new(&[]);
        let mut h = hijacking(&mut p);
        let fail = r#"
            local her = Player.GetLocalCharacter()
            Human.Knockdown(her, 2)
            Vehicle.HijackAbort(her)
            Event.Create(Event.TimerRelative, { 5 }, function()
                Vehicle.HijackAbortDone(her)
            end, {})"#;
        scripts(&mut h).run(fail, "test").unwrap();
        assert!(!free_after(&mut p, &mut h, 4.8));
        assert!(free_after(&mut p, &mut h, 0.4));
    }

    // Unlinked, she stays at her place (0x822A3758): the vehicle carries
    // her no more, whatever plays next.
    #[test]
    fn thrown_off_the_vehicle_no_longer_carries_her() {
        let mut p = Play::new(&[]);
        p.active.as_mut().unwrap().clip = Some(3);
        assert!(p.run(r#"Human.SetState(1, "InVehicle", "ActionHijackHijackerFailA")"#));
        assert_eq!(p.active.as_ref().unwrap().clip, Some(3));
        assert!(p.run(
            r#"Human.SetState(1, "Upright", "MeleeKnockedDown")
               Vehicle.HijackAbort(1)"#
        ));
        assert_eq!(p.active.as_ref().unwrap().clip, None);
    }

    // Done, the seat's camera starts from its own place as she drives, not
    // from the hijack's; failed, she is on foot again.
    #[test]
    fn the_hijacks_camera_ends_with_it() {
        for end in ["HijackComplete", "HijackAbortDone"] {
            let mut p = Play::new(&[("seat_driver", "VZ Soldier")]);
            p.game.scene.player.as_mut().unwrap().chase_target = Some((Vec3::ONE, 4.0));
            assert!(!p.run(&format!("Vehicle.{end}(1)")));
            let player = p.game.scene.player.as_ref().unwrap();
            assert_eq!(player.chase_target, None, "{end}");
        }
    }

    /// Every frame of a made-up truck driven off with her beside it, the
    /// log `on` or off: before the hijack, through two stages of it, and
    /// after it ends by `end`. The camera, her and the truck after each
    /// frame, to the last bit, and the frame's line.
    fn filmed(on: bool, end: &str) -> Vec<(Vec<u32>, Option<String>)> {
        const DT: f32 = 1.0 / 60.0;
        let mut p = Play::new(&[("seat_driver", "VZ Soldier")]);
        let mut physics = m2_engine::Physics::new();
        physics.add_static(
            m2_engine::StaticKey::Cell(1),
            &m2_engine::CollisionShape::cuboid(Vec3::new(200.0, 0.5, 200.0)),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        let id = physics.add_vehicle(&p.game.scene.vehicles[0].spec, Vec3::ZERO, 0.6);
        p.game.scene.vehicles[0].id = Some(id);
        let mut frames = Vec::new();
        for frame in 0..80 {
            match frame {
                0 => p.active = None,
                20 => p.active = Some(under_way()),
                30 => assert!(p.run(r#"Human.SetState(1, "InVehicle", "ClimbUp")"#)),
                45 => assert!(p.run(r#"Human.SetState(1, "InVehicle", "ThrowOut")"#)),
                60 => {
                    assert!(!p.run(&format!("Vehicle.{end}(1)")));
                    // As `Hijacks::tick` has it once `follow` says so.
                    p.active = None;
                }
                _ => {}
            }
            let controls = m2_engine::VehicleControls {
                throttle: 0.5,
                steer: 0.2,
                ..Default::default()
            };
            physics.drive(id, controls);
            physics.step(DT);
            let at = physics.vehicle_transform(id).unwrap();
            let scene = &mut p.game.scene;
            let her = scene.player.as_mut().unwrap();
            her.character.position = at.transform_point3(Vec3::new(2.0, 0.0, 1.0));
            let line = film(on, p.active.as_mut(), &physics, her, &scene.vehicles, DT);
            let view = her.view(60.0, 16.0 / 9.0);
            let mut all = view.view.to_cols_array().to_vec();
            all.extend(view.projection.to_cols_array());
            all.extend(at.to_cols_array());
            for v in [her.eye(), her.character.position, her.character.velocity] {
                all.extend(v.to_array());
            }
            all.extend([her.yaw, her.pitch, view.near, physics.time()]);
            frames.push((all.into_iter().map(f32::to_bits).collect(), line));
        }
        frames
    }

    #[test]
    fn the_camera_log_has_a_line_each_frame_and_changes_nothing() {
        let off = filmed(false, "HijackComplete");
        let on = filmed(true, "HijackComplete");
        assert!(off.iter().all(|f| f.1.is_none()), "off, not one line");
        for (i, (a, b)) in off.iter().zip(&on).enumerate() {
            assert_eq!(a.0, b.0, "frame {i}: the same to the last bit");
        }
        // It did move, or this shows nothing.
        assert!(on[20..60].windows(2).all(|w| w[0].0 != w[1].0));
        for (i, (_, line)) in on.iter().enumerate().take(60).skip(20) {
            let line = line.as_ref().unwrap_or_else(|| panic!("frame {i}"));
            let stage = match i {
                ..30 => " stage=0 action=none ",
                30..45 => " stage=1 action=ClimbUp ",
                _ => " stage=2 action=ThrowOut ",
            };
            assert!(line.starts_with("hijack frame: time="), "{line}");
            assert!(line.contains(stage), "frame {i}: {line}");
        }
    }

    #[test]
    fn the_camera_log_has_no_line_outside_a_hijack() {
        for end in ["HijackComplete", "HijackAbortDone"] {
            for (i, (_, line)) in filmed(true, end).iter().enumerate() {
                // Not before it, nor from the frame it ends in on.
                let hijack = (20..60).contains(&i);
                assert_eq!(line.is_some(), hijack, "{end}, frame {i}: {line:?}");
            }
        }
    }

    #[test]
    fn seats_by_name_or_by_hex_hash() {
        assert_eq!(seat_hash("seat_driver"), 0xf8b8_325f);
        assert_eq!(seat_hash("d0559110"), 0xd055_9110);
        assert_eq!(
            seat_hash(&m2_engine::population::seat_name(0xf8b8_325f)),
            0xf8b8_325f
        );
    }

    #[test]
    fn the_scripts_hud_calls_are_kept_with_their_nils() {
        let lua = mlua::Lua::new();
        lua.load("MrxGuiManager = { ToggleHud = function(_, on) toggled = on end }")
            .exec()
            .unwrap();
        lua.load(GUI_CALLS).exec().unwrap();
        // The scripts import the game's own module over it; kept again.
        lua.load("MrxGuiHudActionHijack = { ShowButton = function() shown = true end }")
            .exec()
            .unwrap();
        lua.load(GUI_CALLS).exec().unwrap();
        lua.load(GUI_CALLS).exec().unwrap();
        lua.load(
            r#"MrxGuiHudActionHijack.ShowButton(1, 7, 0.75, nil, 0.5)
            MrxGuiManager.ToggleHud(1, false, "hijack")"#,
        )
        .exec()
        .unwrap();
        // The game's own functions still run.
        assert!(!lua.globals().get::<bool>("toggled").unwrap());
        assert!(lua.globals().get::<bool>("shown").unwrap());
        let calls: mlua::Table = lua.globals().get("__m2_gui_calls").unwrap();
        // Once each, though wrapped again.
        assert_eq!(calls.raw_len(), 2);
        let show: mlua::Table = calls.get(1).unwrap();
        assert_eq!(show.get::<String>(2).unwrap(), "ShowButton");
        assert_eq!(show.get::<i64>("n").unwrap(), 5);
        assert!(show.get::<mlua::Value>(6).unwrap().is_nil());
        assert_eq!(show.get::<f64>(7).unwrap(), 0.5);
        let toggle: mlua::Table = calls.get(2).unwrap();
        assert_eq!(toggle.get::<String>(1).unwrap(), "MrxGuiManager");
        assert_eq!(toggle.get::<String>(5).unwrap(), "hijack");
    }

    #[test]
    fn the_vehicle_clip_moves_the_hatch_and_what_hangs_on_it() {
        // Hull (0), hatch on it (1), handle on the hatch (2), gun (3).
        let t = |x: f32, y: f32| Mat4::from_translation(Vec3::new(x, y, 0.0));
        let nodes = VehicleNodes {
            locals: vec![Mat4::IDENTITY, t(0.0, 2.0), t(0.5, 0.0), t(0.0, 1.0)],
            parents: vec![None, Some(0), Some(1), Some(0)],
            names: vec![1, 2, 3, 4],
        };
        // The hatch thrown up a metre.
        let posed = posed_under(&nodes, &[(1, t(0.0, 3.0))]);
        let at: Vec<(usize, Vec3)> = posed
            .iter()
            .map(|&(i, m)| (i, m.transform_point3(Vec3::ZERO)))
            .collect();
        assert_eq!(
            at,
            vec![(1, Vec3::new(0.0, 3.0, 0.0)), (2, Vec3::new(0.5, 3.0, 0.0))],
            "the hatch and its handle move; the hull and gun stand as posed"
        );
    }

    #[test]
    fn the_pad_numbers_match_the_scripts() {
        for (name, number) in m2_game::hijack::BUTTONS {
            let ours = PAD.iter().find(|(_, n)| *n == number);
            assert!(ours.is_some(), "{name} ({number}) has no key");
        }
    }

    /// The Scorpion's rounds: press right (8, melee), then tap down (6,
    /// jump); a hold and an alternate of the face buttons; a stick push.
    #[test]
    fn the_keyboard_hint_names_the_keys_of_the_game_s_icons() {
        let keys = crate::input::Bindings::default();
        let game = |mode: &str, buttons: &[u32]| Minigame {
            mode: mode.into(),
            buttons: buttons.to_vec(),
            left: 2.0,
            hold: None,
        };
        let hint = |mode: &str, buttons: &[u32]| key_hint(&game(mode, buttons), &keys);
        assert_eq!(hint("press", &[8]).as_deref(), Some("F"));
        assert_eq!(hint("tap", &[6]).as_deref(), Some("Space"));
        assert_eq!(hint("hold", &[5]).as_deref(), Some("hold E"));
        assert_eq!(
            hint("alternate", &[7, 8]).as_deref(),
            Some("R and F in turn")
        );
        assert_eq!(hint("press", &[12]).as_deref(), Some("S"));
        assert_eq!(hint("press", &[]), None);
    }
}
