//! What a tick does: the player on foot (or the free camera), physics and
//! animation, and where the frame is seen from.

use std::collections::{HashMap, HashSet};

use m2_engine::atmosphere::{AtmosphereMix, ScriptAtmosphere};
use m2_engine::durability::{BlastPush, CrashHow, Explosion};
use m2_engine::physics::float_depth;
use m2_engine::water_effects::WaterEffect;
use m2_engine::{
    CatalogueEntry, Install, Physics, StaticKey, Templates, VehicleControls, VehicleSpec, World,
};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3, Vec4, Vec4Swizzles};
use m2_render::{POINT_LIGHTS, PointLight, View};

use crate::binoculars::Binoculars;
use crate::camera::FlyCamera;
use crate::combat::{self, Combat, Effect, Field, Weapon};
use crate::config::CameraConfig;
use crate::destruct::{Blast, Crashed, Crasher, Destruction};
use crate::drops::{Drops, Soldier};
use crate::input::{Action, Input};
use crate::mission::{WATERLINE, template_models};
use crate::moving::MovingProps;
use crate::player::{ChaseRig, Intent, Player};
use crate::props::Props;
use crate::save::SaveGame;
use crate::scene::{ParkedVehicle, Scene};
use crate::startup::Startup;
use crate::support::{self, Call, Impact, Support};
use crate::ui::HudInfo;

/// Where a vehicle of the layers stands.
struct Spot<'a> {
    entity: u32,
    name: &'a str,
    at: Vec3,
    yaw: f32,
    /// Its whole authored turn.
    rotation: Quat,
}

/// How quickly her lens eases to its gun's share aiming and back, a second
/// (invented).
const LENS_EASE: f32 = 8.0;
/// How fast a turret turns after the camera, radians a second, when its
/// template doesn't say (invented). Its gun tilts by the 360's pitch
/// spring ([`m2_engine::vehicle::pitch_spring`]), which has no speed.
const TURRET_RATE: f32 = 1.2;
/// How near a building the town's sounds play, metres.
const TOWN_REACH: f32 = 150.0;

/// The scripts put vehicles they don't need yet far under the island:
/// those below this height aren't placed.
const HIDDEN_BELOW: f32 = -1000.0;

/// A vehicle held where it stands, far from her, is let go once she is
/// this much nearer than the island's full-detail ground reaches and
/// ground is found within this far under it, metres.
const HOLD_SLACK: f32 = 100.0;
const HOLD_GROUND: f32 = 30.0;

/// The effects vehicles' parts keep going are asked for again this often,
/// seconds.
const HELD_FX_GAP: f32 = 0.05;

/// A vehicle knocks loose what it hits that comes loose (traffic lights,
/// plants, barricades, poles: their `PHY2` has bodies that move) at this
/// speed or more (m/s), pushing with its engine counting as this one, and
/// when its momentum is at least this many times the mass to shift
/// (kg m/s per kg). Invented: a car fells a lamp post or a plant, a tank
/// a parked car.
const KNOCK_SPEED: f32 = 1.0;
const PUSH_SPEED: f32 = 1.5;
const KNOCK_RATIO: f32 = 4.0;
/// What it knocks loose flies off a little faster than the two go on
/// together, so it clears the vehicle, this much up (m/s), toppling the
/// way it was hit at this many radians a second per m/s.
const FLING: f32 = 1.1;
const FLING_UP: f32 = 1.0;
const TOPPLE: f32 = 0.3;

/// A bomb lands on what it first meets falling from this far above her
/// (metres).
const BOMB_DROP: f32 = 600.0;

/// Seconds the scripts' loading screen is up before the log says so, for
/// the game checks: past their streaming wait's own 30 s limit
/// (0x82B7CBA4) with its fades. Only a log line; the screen stays theirs.
const SCREEN_STUCK: f32 = 40.0;

/// How many passers-by may be out: the density zone's people count, and
/// none new while a pursuit is on (`pursuit`). From the 360 code:
/// `Population_TopUp` 0x82266090 sets the people wanted to 0 while its
/// pursuit flag (0x82F0BF08) is set, so no passer-by comes out; those out
/// are left to the despawn passes. Outside every zone the port keeps none
/// (the 360's 2 is rank 13's, with its rings).
fn walker_cap(zone: Option<&m2_engine::population::DensityZone>, pursuit: bool) -> usize {
    if pursuit {
        0
    } else {
        // Outside every zone, 2 (0x82233B88).
        zone.map_or(m2_engine::road_population::DEFAULT_WANTED as usize, |z| {
            z.people as usize
        })
    }
}

/// A helicopter's own ahead and across for the movement stick `movement`
/// seen from a camera turned `yaw`, the helicopter standing at `at`
/// (0x824307C0).
pub(crate) fn heli_sticks(movement: Vec2, yaw: f32, at: Mat4) -> (f32, f32) {
    let cam_ahead = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let cam_right = Vec3::new(-yaw.cos(), 0.0, yaw.sin());
    let way = cam_ahead * movement.y + cam_right * movement.x;
    let h = at.transform_vector3(Vec3::Z);
    let h = h.x.atan2(h.z);
    let own_ahead = Vec3::new(h.sin(), 0.0, h.cos());
    let own_right = Vec3::new(-h.cos(), 0.0, h.sin());
    (
        way.dot(own_ahead).clamp(-1.0, 1.0),
        way.dot(own_right).clamp(-1.0, 1.0),
    )
}

#[derive(Debug)]
pub struct Game {
    pub scene: Scene,
    pub camera: FlyCamera,
    /// Photo mode, while it is on ([`crate::photo`]): its camera stands in
    /// for every other in [`Game::view`]; nothing here ticks meanwhile
    /// (the app stops calling [`Game::tick`]).
    pub photo: Option<crate::photo::PhotoMode>,
    /// The menus' Brightness and shadows ([`Picture`]).
    pub picture: Picture,
    /// Playing as Jennifer rather than flying the camera: on in a vehicle
    /// too (that is [`Player::driving`](crate::player::Player::driving)).
    pub on_foot: bool,
    /// Seconds to the next look for parking spots.
    park_wait: f32,
    /// Looks for parking so far; each widens the search and allows
    /// steeper ground, until [`PARK_TRIES`] give up.
    park_tries: u32,
    pub combat: Combat,
    /// The island's placed objects worn down and brought down by blasts.
    pub destruction: Destruction,
    /// The placed pickups she took since the scripts last heard (their
    /// entities): each a `WeaponEvent` "pickup" for her
    /// ([`crate::mission`]).
    pub picked_up: Vec<u32>,
    /// What she took that has no object of its own here (a crate's
    /// contents, a dropped gun, cash): its template and where it lay. The
    /// scripts get a `WeaponEvent` "pickup" for each, on an object made
    /// for it ([`crate::mission`]), as the 360 raises the event for any
    /// pickup (0x82281CD0).
    pub picked_up_loose: Vec<(u32, Vec3)>,
    /// Each vehicle model's load bed, its `HP_Truckbed` node in its own
    /// space, by model (`None`: it has none), as looked up.
    beds: HashMap<u32, Option<Vec3>>,
    /// Each vehicle model with a load bed, its own collision (its `PHY2`,
    /// model space), which the goods on the bed lie on, by model.
    bed_shapes: HashMap<u32, BedShape>,
    /// The scripts' vehicles whose load bed's goods were logged (taken up,
    /// or what stood near and why not), by index.
    beds_told: HashSet<usize>,
    /// How far the reused slots are read ([`Scene::reused_since`]).
    reused_seen: usize,
    /// Log only: the goods loaded so far and how many frames more each
    /// frame's sleep is logged after the last load ([`CARGO_WAKE_LOG`]).
    cargo_watch: (usize, u32),
    /// Log only: the vehicle she last drove, and how many frames more
    /// its loads' bed test is logged ([`CARGO_SEAT_LOG`]).
    cargo_seat: (Option<usize>, u32),
    /// For checks: the vehicle she drives with goods aboard, the goods
    /// aboard when she sat in, how far she has driven it, metres, where
    /// it was last frame, and the next mark to log at ([`CARGO_MARKS`]).
    cargo_drive: Option<CargoDrive>,
    /// The helicopters' winches ([`crate::winches`]).
    pub winches: crate::winches::Winches,
    /// Layer entities of the island's vehicles asked for so far.
    fetched: HashSet<u32>,
    /// The layers' parked vehicles' whole authored turns, by entity:
    /// placed as authored ([`place`]).
    authored: HashMap<u32, Quat>,
    /// The island's vehicles placed and still watched: entity, body,
    /// where it was put and how, and how many steps logged so far
    /// ([`Game::log_first_steps`]).
    pub(crate) just_placed: Vec<Watched>,
    /// The scripts' (mission) vehicles placed as authored (their layer
    /// entity's `Transform`), by guid: where and turned how
    /// (`--parked-settle-check`).
    pub(crate) authored_guids: HashMap<u32, (Vec3, Quat)>,
    /// The scripts' vehicles placed where they said ([`Put::Given`]), by
    /// guid: where and turned how (`--parked-settle-check`).
    pub(crate) given_guids: HashMap<u32, (Vec3, Quat)>,
    /// The island's traffic spawners and what they have out.
    pub traffic: crate::traffic::Traffic,
    /// A pursuit's gunships ([`crate::gunships`]).
    pub gunships: crate::gunships::Gunships,
    /// A pursuit's cars ([`crate::pursuers`]).
    pub pursuers: crate::pursuers::Pursuers,
    /// The `AiHintNode` points AI vehicles' path searches go by
    /// ([`crate::path_hints`]).
    pub path_hints: crate::path_hints::PathHints,
    /// The armies' patrols gone after a foe.
    pub assaults: crate::pursuers::Assaults,
    /// Vehicles the mission scripts send along a path (`crate::paths`).
    pub paths: crate::paths::PathMoves,
    /// Traffic on the road network (`crate::roads`).
    pub roads: crate::roads::RoadTraffic,
    /// The road graph the GPS route is searched on
    /// ([`m2_engine::gps_route`]), made the first time it is asked for.
    road_graph: Option<std::sync::Arc<m2_engine::gps_route::RoadGraph>>,
    /// With `M2_LIFE_CENSUS=<seconds>` (or `--traffic`): how often to log
    /// what lives near her ([`Game::life_census`]), the seconds run and
    /// the seconds since the last.
    pub census: Option<(f32, f32, f32)>,
    /// Seconds to the next look for the island's vehicles near the player.
    vehicle_wait: f32,
    /// The layers the game starts with, which the island's vehicles come
    /// from; `None` places them from every static layer (`--mission`,
    /// where the scripts' own layers rule).
    pub startup: Option<Startup>,
    /// Seconds since the scripts put the loading screen up
    /// (`Net.SetLoadingScreen(true)`); `None` once they take it down
    /// (`MrxState._GlobalExit`, after the streaming wait).
    pub arrival: Option<f32>,
    /// The world stands still while the scripts wait for the streaming
    /// ([`m2_game::mission::Mission::world_stopped`]).
    pub stopped: bool,
    /// The PDA held the world still in the last step ([`Self::pda_pauses`]).
    pub pda_paused: bool,
    /// A co-op session is on ([`crate::coop::Coop::tick`]).
    pub online: bool,
    /// Whether the HUD's scripts have the PDA open, once they run
    /// ([`crate::gamehud::GameHud::pda_open`]).
    pub pda_open: Option<bool>,
    /// The mission's scripts would not have the PDA open now
    /// ([`crate::mission`], `pda_refused`).
    pub pda_refused: bool,
    /// How many times the scripts (or the start) have put her somewhere,
    /// for the new game's cover ([`crate::cover`]) and the loading screen's
    /// wipe back ([`crate::loading`]).
    pub placements: u32,
    /// The start-up's state layers have their models up.
    props_up: bool,
    /// The driver's throttle last tick, -1 (reverse) to 1.
    pub throttle: f32,
    /// The drive axis a tank's camera heard of last tick, not the left stick's
    /// ([`crate::drive_controls::Asked::camera_drive`]).
    pub camera_drive: crate::drive_controls::CameraDrive,
    /// Her steering last tick, -1 to 1, positive to the left (the
    /// seated driver's pose follows it: [`crate::hijack`]).
    pub steer: f32,
    /// What stops her vehicle dead, for the log ([`crate::halt`]).
    halts: crate::halt::Halts,
    /// How her motorbike steers, for the log ([`crate::bike_log`]).
    bikes: crate::bike_log::BikeLog,
    /// Each step aboard a tank writes where its camera is
    /// (`--tank-camera-log`, [`crate::tank_camera_log`]).
    pub tank_camera_log: bool,
    /// Each frame of a hijack writes where its camera is
    /// (`--hijack-camera-log`, [`crate::hijack_camera_log`]).
    pub hijack_camera_log: bool,
    /// Seconds until vehicles' held effects are next asked for.
    held_fx_wait: f32,
    /// The light of the atmosphere region the player is in.
    pub sky: AtmosphereMix,
    /// How far the light's screen overlay has scrolled.
    screen_scroll: m2_engine::atmosphere::ScreenScroll,
    /// Lights blasts' scripts set, seconds before each comes in
    /// ([`m2_game::atmosphere_script`]).
    script_lights: Vec<(f32, ScriptAtmosphere)>,
    /// The first view's focus as the scripts change it
    /// (`Graphics.Camera.SetFocusParams`), and how many calls it has taken.
    pub focus: m2_engine::camera_focus::FocusBlend,
    pub focus_calls: u32,
    /// Her rounds fired as of the last frame, and the draw for the scope's
    /// kick ([`Game::aim_lens`]).
    scope_fired: u32,
    scope_draw: u32,
    /// The first view's field of view (radians) and near and far distances
    /// as the scripts change them (`Graphics.Camera.SetFovParams`,
    /// `SetNearFar`), and how many calls each has taken.
    pub fov_blend: m2_engine::camera_blend::Blend<1>,
    pub near_far_blend: m2_engine::camera_blend::Blend<2>,
    pub camera_calls: [u32; 2],
    /// What each template's script does to the light when its object
    /// comes into being, once asked ([`template_light`]).
    object_lights: std::collections::HashMap<u32, Option<(f32, ScriptAtmosphere)>>,
    /// Props that move on their own.
    moving: MovingProps,
    /// Her support: the items she holds and the call under way; her
    /// health when it last stepped (hurt, a call is called off).
    pub support: Support,
    /// Her camera's shake this frame ([`Support::shake_step`]).
    pub shake_view: m2_engine::camera_shake::ShakeView,
    support_hp: f32,
    /// Money she has picked up since the scripts last heard: cash and
    /// fuel ([`crate::mission::MissionLink`] gives them to the scripts).
    pub earned: Vec<(u32, u32)>,
    /// How many times the scripts have cleared her GPS (`Player.ClearGPS`,
    /// 0x82439190), for the HUD, which keeps her destination.
    pub gps_clears: u32,
    /// The soldier script's count of deaths and rolls: what the dead
    /// leave ([`crate::drops`]), and how many have.
    drops: Drops,
    dropped: u32,
    /// The pickups she has stood at and left lying, each logged once
    /// with why.
    refused: std::collections::HashSet<(u32, u32)>,
    /// The pickups, crates and emplaced guns the state layers place.
    pub placed: crate::placed::Placed,
    /// The scripts have turned her controls off (a loading fade).
    pub input_locked: bool,
    /// A dialog box of the scripts is up (Fiona's contract menu): it
    /// has the controls (`MrxGuiDialogBox._HandleInputEvent` takes the
    /// pad's events), so she stands still and has no crosshair.
    pub dialog_up: bool,
    /// The scripts have her in cinematic mode (`Player.SetCinematicMode`:
    /// the HQ's briefings, Fiona's talk). On the 360 that pushes a
    /// control mode of its own onto the player's stack of modes
    /// (8243AE00: a 0x1c-byte mode, vtable 820ecb50, kept at player+0x1a4,
    /// added by 824384D8) whose camera is the scene's (824453C0); while it
    /// is on top she does not move, act or aim, though the scripts turn
    /// her input on between their shots (`Player.SetInputEnabled(true)`
    /// mid-briefing). That the mode keeps the stick and buttons from her
    /// is inferred: from it taking her camera and from the briefings in
    /// play, where she stands through them.
    pub cinematic: bool,
    /// She is inside an HQ, the PMC's or a faction's
    /// ([`m2_game::mission::Mission::in_hq`]).
    pub in_hq: bool,
    /// The scripts' countdown ticked since autoplay last looked (a
    /// `ui_HUD_Timer_` cue: OilCon002's 15 minutes).
    pub countdown_tick: bool,
    /// Models taken only by their action hijack while crewed (an entrance
    /// in the data, [`crate::hijack`]): the use key doesn't get her in.
    pub hijack_only: HashSet<u32>,
    /// The vehicle whose hijack the use key would start now (her in
    /// reach of one of its hijack entrances, [`crate::hijack`]), set each
    /// frame the hijack system looks.
    pub hijack_near: Option<usize>,
    /// The steering a hijack's scripts hold their vehicle at, left positive
    /// ([`hold_hijack_steer`]).
    pub hijack_steer: Option<(m2_engine::VehicleId, f32)>,
    /// What her last press of the use key on foot picked to get into:
    /// the vehicle, or `Some(None)` for none (refused, blocked, locked or
    /// out of reach). Taken by the autoplayer.
    pub use_picked: Option<Option<usize>>,
    /// Vehicles (by guid) the scripts keep for themselves
    /// (`Vehicle.Usable(vehicle, false)`): the use key doesn't get her in.
    pub unusable: HashSet<u32>,
    /// The vehicle she last got into: the use key sticks to its entrances
    /// ([`entrance_pick`]).
    pub last_vehicle: Option<usize>,
    /// The vehicles whose guns the log has told of ([`first_seat_line`]).
    seats_logged: std::collections::HashSet<(u32, String)>,
    /// The island's ladders ([`crate::ladders`]).
    pub ladders: crate::ladders::Ladders,
    /// The island's benches, chairs and the like, calling people over
    /// ([`crate::social`]).
    pub social: crate::social::Social,
    /// The ladder she is on.
    pub climb: Option<crate::ladders::Climbing>,
    /// The vehicle the use key seated her in and her seat's `SeatLink`
    /// name ([`crate::ride`]); while she rides any other, or none is
    /// given, she sits at the wheel.
    pub ride: Option<(usize, u32)>,
    /// The seat (its `SeatLink` name) she sat down in before she slid over
    /// to the one she has, until the scripts are told of it.
    pub slid_from: Option<u32>,
    /// The seats (vehicle guid, `SeatLink` name) the scripts sat someone
    /// of theirs in ([`crate::ride::split_script_seats`]).
    pub script_seats: HashSet<(u32, u32)>,
    /// The vehicle (guid) she has just taken and those of its seats whose
    /// riders, the scripts' own, she put out: for the mission to bring
    /// them out, and any other foe of the scripts' aboard.
    pub taken: Option<(u32, Vec<u32>)>,
    /// The vehicle and turret ([`m2_engine::vehicle::VehicleSpec::aimers`])
    /// her seat aimed last frame; let go, it turns back to centre.
    pub aimed: Option<(usize, usize)>,
    /// The vehicle and seat she asked to stow the prisoner she carries
    /// in, with the use key at its entrance (`StowHvt`), for the mission
    /// to seat them ([`crate::ride::stow_seat`]).
    pub stow: Option<(usize, u32)>,
    /// Her getting in or out by the clips, under way ([`crate::boarding`]).
    pub boarding: Option<crate::boarding::Boarding>,
    /// What has her hands and her controls, for the log.
    hands: crate::hands::HandsWatch,
    /// A helicopter's bail-out prompt ([`crate::action_prompt::ExitConfirm`]).
    pub exit_confirm: crate::action_prompt::ExitConfirm,
    /// `Player.SetSeatMovementLocks`' three locks (the player record's
    /// +0x44D, +0x44E, +0x44F), true letting her: get into a vehicle
    /// (the use picker 0x82432F68 offers entrances only while +0x44D is
    /// set), get out (the vehicle input 0x8242E7A0 sends an exit only
    /// while +0x44E is), and a third that nothing in the 360 code reads.
    pub seat_locks: [bool; 3],
    /// Got in by a boarding entrance (`EntranceParameters` `bBoarding`, a
    /// boat's from the water): the vehicle, and the seat it gave her,
    /// which she is put out of onto the deck once in
    /// ([`crate::ride::boards_onto_deck`]).
    pub onto_deck: Option<(usize, Option<u32>)>,
    /// Stood up aboard by a boarding entrance: the vehicle and how long
    /// since, watched for [`DECK_WATCH`] seconds to say in the log whether
    /// she stayed on its deck ([`deck_verdict`]; log only, the game check's).
    pub deck_watch: Option<(usize, f32)>,
    /// The field of view (degrees, bottom to top) and the screen's width
    /// over its height the last frame was drawn with: what the scripts'
    /// camera sees (`Event.ObjectIsVisible`).
    pub lens: (f32, f32),
    /// The scripts seated her in the vehicle she is in (the start's boat), rather
    /// than she getting in herself: no remark on it ([`car_remark`]).
    pub scripts_seated: bool,
    /// The vehicle she got into last by taking the seat from its rider
    /// through a door ([`crate::ride::taken_through_door`]): her remark on
    /// it is due ([`Game::car_remark_due`]). `None` for one whose seat was
    /// empty.
    pub robbed: Option<usize>,
    /// The scripts' context action she stands at (`Pg.AddContextAction`:
    /// an HQ exit, a starter's talk), its object and prompt, as the
    /// mission last found it; the use key takes it before anything else.
    pub context: Option<(u32, String)>,
    /// That action's text as the scripts gave it (`[neut]` and text ids in
    /// it), for the game's HUD; `None` for the port's own.
    pub context_script: Option<String>,
    /// The context action she took with the use key, for the mission to
    /// tell the scripts.
    pub context_taken: Option<u32>,
    /// The scripts' helicopter she rides in as a passenger, its own pilot
    /// flying it (PmcCon003's Lucky Lady): not one of hers to fly, so she is
    /// kept where the scripts have it ([`crate::mission`]).
    pub aboard: Option<u32>,
    /// The seat she has there, once its helicopter flies in the scene.
    pub aboard_seat: Option<AboardSeat>,
    /// The one she last got out of by the use key, hers to board again.
    pub rode: Option<u32>,
    /// The scripts' camera shot for a scene (the HQ's briefings), while
    /// it lasts: the frame is seen from it ([`Shot::view`]).
    pub shot: Option<Shot>,
    /// The scripts' camera's view (eye, forward) while a scene's script
    /// directs it (`Camera.SetPosition`, `SetLookAt`, `Follow`, `Hold`,
    /// `Blend`: [`m2_game::script_camera`]); a shot comes first.
    pub script_view: Option<(Vec3, Vec3)>,
    /// Seconds the HUD's save icon has left up after the game was saved
    /// ([`SAVE_ICON_SECONDS`]).
    pub save_icon: f32,
    /// Vehicle doors the scripts open or shut (`Vehicle.OpenDoor`,
    /// `CloseDoor`): the vehicle's guid, the door's `Name` hash and
    /// whether it opens; taken by the doors' swinging
    /// ([`crate::hijack::Hijacks`]).
    pub door_requests: Vec<(u32, u32, bool)>,
    /// Clips the scripts hold characters in by name (a faction HQ's
    /// briefing, [`crate::raw`]).
    pub raw: crate::raw::RawClips,
    /// The model the scripts last dressed the player in
    /// (`Player.SetOutfit`: the wardrobe), till it is put on her
    /// ([`Game::dress`]).
    pub outfit_wanted: Option<String>,
    /// Her grappling hook ([`crate::grapple`]).
    pub grapple: crate::grapple::Grappler,
    /// The grapple pulled her to a helicopter's entrance: its hijack is
    /// to start as the use key starts it ([`crate::hijack`]).
    pub grapple_handoff: bool,
    /// Seconds before the factions' attitudes are asked of the scripts again.
    pub attitude_wait: f32,
    /// Witnesses reporting her: guid, faction and seconds since they set
    /// off ([`crate::mission`]).
    pub reporters: Vec<(u32, &'static str, f32)>,
    /// The vehicle she drove at the last look for her deeds: taking
    /// another is a hijack for its faction ([`crate::mission`]).
    pub deed_seat: Option<usize>,
    /// The AI manager's reporter slots ([`m2_engine::reporters`]).
    pub report_slots: m2_engine::reporters::Reporters,
    /// Whether an army pursued her last frame.
    pub pursued: bool,
    /// The horn held this tick (driving), and its presses not yet taken
    /// ([`Game::take_honks`]).
    pub honking: bool,
    /// A semi's engine gain over its cue's
    /// ([`crate::config::EnhancedConfig::semi_engine_gain`]).
    pub semi_gain: f32,
    honks: u32,
    /// Seconds each vehicle (by index) has had a quarter or more of its
    /// box under the water, and those that have sunk ([`Game::sink`]).
    in_water: HashMap<usize, f32>,
    sunk: HashSet<usize>,
    /// The mission vehicles that sank, not yet told to the scripts
    /// ([`Game::take_sunk`]).
    sunk_guids: Vec<u32>,
    /// Vehicles that knocked something loose: each one's id, label, its
    /// vertical velocity just before, and seconds until it is looked at
    /// again (the knock-up check's log, [`KICK_LOOK`]).
    kicks: Vec<(m2_engine::VehicleId, String, f32, f32)>,
    /// Her vehicle disguise ([`crate::disguise`]).
    pub disguise: crate::disguise::Disguise,
    /// The vehicle she drove last tick and the shots fired from it by
    /// then, for her disguise's shot from the vehicle (0x822FA410).
    pub disguise_shots: Option<(usize, u32)>,
    /// The shakes her pad is asked for (the rumble queue: `Pg.Rumble`, a
    /// fall's impact), each its seconds, for the pad to take.
    pub rumble: Vec<f64>,
    /// Scene vehicles that hit a person for at least
    /// [`crate::npc::VEHICLE_HIT_GIVES_AWAY`] since the mission last took
    /// them (her disguise).
    pub vehicles_hit_someone: Vec<usize>,
    /// Keyed actions the scripts asked for (`Human.DoAction`: the player's
    /// verify photo `VerifyCamera`), each with its seconds left, ended for the
    /// scripts' `HumanActionComplete` ([`crate::mission`]).
    pub actions: Vec<(u32, String, f32)>,
    /// Her clip for the keyed action under way, whose `Complete` ends it.
    pub action_clip: Option<usize>,
}

/// A camera shot the scripts asked for (`Camera.SetShot`): the engine's
/// named shot from one object to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    /// `OverTheShoulderLeft`, `OverTheShoulderRight` (the HQ's briefings).
    pub name: String,
    pub base: u32,
    pub target: u32,
    /// Where it sees from and looks at, as last placed
    /// ([`Shot::place`]); `None` until both objects are known.
    pub view: Option<(Vec3, Vec3)>,
    /// Whether the log has said it could not be placed.
    pub unplaced_logged: bool,
}

/// The over-the-shoulder shots, from the 360 code (the shot camera's
/// update, 0x824C7E78, keyed by the shot's name hash): the eye stands at a
/// hardpoint of the base's (one for each side), this far along the base's
/// own x axis (+ for `OverTheShoulderLeft`, - for `Right`) and its z axis
/// (behind it), and this far up; it looks across to half way between the
/// two (level), and down by [`SHOULDER_DROP`] for each metre of that.
const SHOULDER_ASIDE: f32 = 0.55;
const SHOULDER_ALONG: f32 = -0.53;
const SHOULDER_UP: f32 = 0.3;
/// The look's fall: its direction is (to the middle, level) with this as
/// its downward part before it is made unit length.
const SHOULDER_DROP: f32 = 0.4;
/// The base's hardpoints the eye stands at, by name hash (their names are
/// not in the code): `OverTheShoulderLeft`'s and `Right`'s.
const SHOULDER_HARDPOINT_LEFT: u32 = 0xa3a5_094a;
const SHOULDER_HARDPOINT_RIGHT: u32 = 0xba8c_a3a8;

/// Where a shot's actor stands: feet, facing (radians clockwise from +z,
/// as the player's and people's) and, for the base, its shot hardpoint
/// in the world if its model has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotActor {
    pub feet: Vec3,
    pub facing: f32,
    pub hardpoint: Option<Vec3>,
}

/// How long the HUD's save icon stays up once the game is saved, seconds:
/// the HUD's own icon (`HandleSaveIconShow`) takes `_knSaveIconTime`
/// (0.5 s, from the scripts) to come in and as long to go; a second
/// between is invented (the save itself is at once here).
pub const SAVE_ICON_SECONDS: f32 = 2.0;

impl Shot {
    /// Whether it is `OverTheShoulderRight` (any other shot is taken as
    /// the left one).
    fn right(&self) -> bool {
        self.name.ends_with("Right")
    }

    /// The base's hardpoint the shot's eye stands at.
    pub fn hardpoint(&self) -> u32 {
        if self.right() {
            SHOULDER_HARDPOINT_RIGHT
        } else {
            SHOULDER_HARDPOINT_LEFT
        }
    }

    /// Places the shot from where its base and target stand: the eye by
    /// the base's hardpoint (its feet when its model has none, as the
    /// engine falls back to the base's place), looking down across to half
    /// way between the two.
    pub fn place(&mut self, base: ShotActor, target: Vec3) {
        let (sin, cos) = base.facing.sin_cos();
        // The base's own axes: z the way it faces, x across.
        let z = Vec3::new(sin, 0.0, cos);
        let x = Vec3::new(cos, 0.0, -sin);
        let side = if self.right() {
            -SHOULDER_ASIDE
        } else {
            SHOULDER_ASIDE
        };
        let anchor = base.hardpoint.unwrap_or(base.feet);
        let eye = anchor + x * side + z * SHOULDER_ALONG + Vec3::Y * SHOULDER_UP;
        let middle = (base.feet + target) * 0.5;
        let level = (middle - eye).with_y(0.0);
        let look = Vec3::new(level.x, -SHOULDER_DROP, level.z).normalize_or(Vec3::Z);
        self.view = Some((eye, eye + look));
    }
}

/// A soldier's pickup is told from the others by its "crate": this, plus
/// how many were left before it.
const DROPPED: u32 = 0x7000_0000;

/// Gives her what her template hands her to throw (`explosives`, from
/// [`Scene::hero_explosives`]: free roam; the contract's scripts give her
/// their own), as many of each as it says, and of what it doesn't name as
/// many as a new game starts with.
fn own_explosives(combat: &mut Combat, explosives: Vec<(String, u32)>) {
    let fresh = Combat::default();
    combat.grenades = fresh.grenades;
    combat.charges = fresh.charges;
    combat.mines = fresh.mines;
    combat.carry_thrown(explosives.iter().map(|(name, _)| name.as_str()));
    for (name, n) in explosives {
        match name.to_ascii_lowercase().as_str() {
            "grenade" => combat.grenades = n,
            "c4" => combat.charges = n,
            "proximity mine" => combat.mines = n,
            _ => {}
        }
    }
}

/// A fall's shake of her pad, seconds: light, heavy and deadly (0.15 at
/// 0x820BB49C, 0.5 at 0x820D9EDC, 1.0 at 0x820BAEE8; 0x82205F20 sends
/// them to the rumble queue, whose reader takes them as the shake's
/// length, 0x8226F070).
pub const FALL_RUMBLE: [f64; 3] = [0.15, 0.5, 1.0];

impl Game {
    pub fn new(scene: Scene, camera: FlyCamera) -> Self {
        crate::stack::here();
        let on_foot = scene.player.is_some();
        let mut combat = Combat::default();
        if let Some(hp) = scene.hero_health() {
            combat.max_hp = hp;
            combat.hp = hp;
        }
        combat.hero_damage = scene.hero_damage();
        if let Some(t) = scene.hero_toss_getup() {
            combat.toss_getup = t;
        }
        if let Some(rifle) = scene.hero_rifle() {
            combat.take_own_rifle(rifle);
        }
        if let Some(arms) = scene.arms() {
            combat.arm(arms, scene.damage_table());
        }
        if let Some(w) = &scene.world {
            let db = &w.index.template_db;
            // Each effect template by name hash: its own `Explosive`, and
            // each `PhysicalLink`'d template's (fx_Explosion_Large's
            // `Explosion (RPG Frag)`), with the link's offset. From the
            // 360 code: a template's object spawns its `PhysicalLink`s at
            // its own transform with the link's (0x82408C30 -> 0x82409AA8).
            let blast = |t: u32| {
                db.explosions.get(&t).map(|e| m2_engine::weapons::Blast {
                    template: t,
                    radius: e.radius,
                    damage: e.damage,
                    min_damage: e.least,
                    max_force: e.force,
                    key: (e.kind != 0).then_some(e.kind),
                    detail: 0,
                    arc: 0.0,
                })
            };
            combat.wreck_blasts = db
                .names
                .iter()
                .filter_map(|(&t, name)| {
                    let mut all: Vec<(Vec3, m2_engine::weapons::Blast)> =
                        blast(t).map(|b| (Vec3::ZERO, b)).into_iter().collect();
                    for l in db.links.get(&t).into_iter().flatten() {
                        all.extend(blast(l.child).map(|b| (l.offset, b)));
                    }
                    (!all.is_empty()).then(|| (m2_assets::name_hash(name), all))
                })
                .collect();
            combat.blast_effects = db
                .explosions
                .iter()
                .filter_map(|(t, e)| {
                    Some((m2_assets::name_hash(db.names.get(t)?), (e.radius, e.force)))
                })
                .collect();
        }
        combat.particle_table = scene.particle_table();
        own_explosives(&mut combat, scene.hero_explosives());
        eprintln!(
            "hero: carries {} grenades, {} C4, {} mines; launcher {} ({:?})",
            combat.grenades,
            combat.charges,
            combat.mines,
            combat.launcher.name,
            combat.launcher_rounds
        );
        let r = &combat.rifle;
        eprintln!(
            "hero: {} rifle {} ({}), {:.0} a minute, clip {}, spare {}, round {}; blasts on her {:?}",
            scene.hero,
            r.name,
            r.model,
            60.0 / r.gap,
            r.clip,
            r.spare,
            r.damage,
            combat.hero_damage
        );
        Self {
            picture: Picture::default(),
            photo: None,
            scene,
            camera,
            on_foot,
            park_wait: 0.0,
            park_tries: 0,
            combat,
            destruction: Destruction::default(),
            picked_up: Vec::new(),
            picked_up_loose: Vec::new(),
            beds: HashMap::new(),
            bed_shapes: HashMap::new(),
            beds_told: HashSet::new(),
            cargo_watch: (0, 0),
            reused_seen: 0,
            cargo_seat: (None, 0),
            cargo_drive: None,
            winches: Default::default(),
            fetched: HashSet::new(),
            authored: HashMap::new(),
            just_placed: Vec::new(),
            authored_guids: HashMap::new(),
            given_guids: HashMap::new(),
            traffic: crate::traffic::Traffic::default(),
            gunships: crate::gunships::Gunships::default(),
            pursuers: crate::pursuers::Pursuers::default(),
            assaults: crate::pursuers::Assaults::default(),
            path_hints: crate::path_hints::PathHints::default(),
            paths: crate::paths::PathMoves::default(),
            roads: crate::roads::RoadTraffic::default(),
            road_graph: None,
            census: std::env::var("M2_LIFE_CENSUS")
                .ok()
                .and_then(|s| s.parse().ok())
                .map(|every: f32| (every, 0.0, every)),
            vehicle_wait: 0.0,
            startup: None,
            arrival: None,
            placements: 0,
            props_up: false,
            throttle: 0.0,
            camera_drive: Default::default(),
            steer: 0.0,
            halts: crate::halt::Halts::default(),
            bikes: crate::bike_log::BikeLog::default(),
            tank_camera_log: false,
            hijack_camera_log: false,
            held_fx_wait: 0.0,
            sky: AtmosphereMix::default(),
            screen_scroll: Default::default(),
            script_lights: Vec::new(),
            focus: Default::default(),
            focus_calls: 0,
            scope_fired: 0,
            scope_draw: 1,
            fov_blend: m2_engine::camera_blend::Blend::new([m2_engine::projection::FOV]),
            near_far_blend: m2_engine::camera_blend::Blend::new([
                m2_engine::projection::NEAR,
                m2_engine::projection::FAR,
            ]),
            camera_calls: [0; 2],
            object_lights: Default::default(),
            moving: MovingProps::default(),
            support: Support::default(),
            shake_view: Default::default(),
            earned: Vec::new(),
            gps_clears: 0,
            drops: Drops::default(),
            dropped: 0,
            refused: std::collections::HashSet::new(),
            placed: crate::placed::Placed::default(),
            input_locked: false,
            stopped: false,
            pda_paused: false,
            online: false,
            pda_open: None,
            pda_refused: false,
            dialog_up: false,
            in_hq: false,
            cinematic: false,
            countdown_tick: false,
            hijack_only: HashSet::new(),
            hijack_near: None,
            hijack_steer: None,
            use_picked: None,
            unusable: HashSet::new(),
            last_vehicle: None,
            seats_logged: Default::default(),
            ladders: Default::default(),
            social: Default::default(),
            climb: None,
            ride: None,
            slid_from: None,
            aimed: None,
            stow: None,
            script_seats: Default::default(),
            taken: None,
            boarding: None,
            hands: Default::default(),
            exit_confirm: Default::default(),
            seat_locks: [true; 3],
            onto_deck: None,
            deck_watch: None,
            support_hp: 0.0,
            lens: (60.0, 16.0 / 9.0),
            context: None,
            context_script: None,
            context_taken: None,
            aboard: None,
            aboard_seat: None,
            rode: None,
            shot: None,
            script_view: None,
            save_icon: 0.0,
            door_requests: Vec::new(),
            raw: crate::raw::RawClips::default(),
            outfit_wanted: None,
            grapple: crate::grapple::Grappler::default(),
            grapple_handoff: false,
            attitude_wait: 0.0,
            reporters: Vec::new(),
            deed_seat: None,
            report_slots: Default::default(),
            pursued: false,
            honking: false,
            honks: 0,
            in_water: HashMap::new(),
            sunk: HashSet::new(),
            sunk_guids: Vec::new(),
            kicks: Vec::new(),
            semi_gain: crate::config::SEMI_ENGINE_GAIN,
            disguise: crate::disguise::Disguise::default(),
            disguise_shots: None,
            rumble: Vec::new(),
            vehicles_hit_someone: Vec::new(),
            actions: Vec::new(),
            action_clip: None,
            scripts_seated: false,
            robbed: None,
        }
    }

    /// Hands her weapon `name` by its template's name, full: a gun taken
    /// up in its place (what she held there dropped), or an explosive
    /// chosen to throw. False if the templates have no hand weapon so
    /// named.
    pub fn give(&mut self, name: &str) -> bool {
        let Some(arms) = self.scene.arms() else {
            return false;
        };
        if let Some(spec) = arms.named(name).filter(|w| w.class.is_some()) {
            let gun = self.combat.stock(spec);
            eprintln!(
                "gun: {} ({:?}), {:.0} a minute, clip {}, spare {}, {} a shot, round {:?}",
                gun.name,
                gun.slot(),
                60.0 / gun.gap,
                gun.clip,
                gun.spare,
                gun.pellets,
                gun.ammo
            );
            self.combat.equip_gun(gun, 0);
            return true;
        }
        let slot = self.combat.throwables.iter().position(|t| {
            t.as_ref()
                .is_some_and(|t| t.name.eq_ignore_ascii_case(name))
        });
        let Some(i) = slot else { return false };
        let max = self.combat.throwables[i].as_ref().map_or(0, |t| t.max);
        match i {
            1 => self.combat.charges = max,
            2 => self.combat.mines = max,
            _ => self.combat.grenades = max,
        }
        self.combat.explosive = i;
        true
    }

    /// Plays as `hero` from now on: their body, clips and health (whole),
    /// and in free roam their own rifle and what they carry to throw.
    pub fn set_hero(
        &mut self,
        backend: &mut dyn m2_render::RenderBackend,
        hero: crate::hero::Hero,
    ) {
        self.scene.load_hero(backend, hero);
        if let Some(hp) = self.scene.hero_health() {
            self.combat.max_hp = hp;
            self.combat.hp = hp;
        }
        // Their own rifle and explosives, as a game started as them has
        // ([`Game::new`]): the rifle unless she has taken up another, the
        // explosives unless the contract's scripts handed her theirs.
        if self.combat.own_rifle
            && let Some(rifle) = self.scene.hero_rifle()
        {
            self.combat.take_own_rifle(rifle);
        }
        if !self.combat.scripted_loadout {
            own_explosives(&mut self.combat, self.scene.hero_explosives());
            eprintln!(
                "hero: {hero} carries {} grenades, {} C4, {} mines",
                self.combat.grenades, self.combat.charges, self.combat.mines
            );
        }
    }

    /// Among the town's buildings: a building placement (a town's batch
    /// or a lone building) within [`TOWN_REACH`] of the listener.
    pub fn near_town(&self) -> bool {
        let (ear, _) = self.listener();
        self.scene.world.as_ref().is_some_and(|w| {
            w.index
                .objects
                .iter()
                .any(|o| !o.named && o.position.distance(ear) < TOWN_REACH)
        })
    }

    /// Whether the layers have asked for entity `entity`'s vehicle
    /// (placed, or still loading).
    pub(crate) fn layers_asked(&self, entity: u32) -> bool {
        self.fetched.contains(&entity)
    }

    /// Island vehicles asked for that have not been placed yet.
    pub fn island_vehicles_loading(&self) -> bool {
        if self.startup.as_ref().is_some_and(Startup::loading) {
            return true;
        }
        let placed = self
            .scene
            .vehicles
            .iter()
            .filter(|v| v.spot.is_some() && v.id.is_some())
            .count();
        placed < self.fetched.len()
    }

    /// Puts up the models of the state layers the game starts with, once
    /// the start-up has said which.
    fn startup_props(&mut self) {
        if self.props_up {
            return;
        }
        let Some(s) = &mut self.startup else { return };
        s.poll();
        let set = match s {
            Startup::Ready(set) => set,
            // Not knowing which, every state layer's people stand.
            Startup::Failed => {
                self.props_up = true;
                self.scene.people.state_layers = None;
                return;
            }
            Startup::Loading(_) => return,
        };
        self.props_up = true;
        self.scene.people.state_layers = Some(set.hashes.clone());
        for e in &set.entities {
            self.scene.props.note_layer([e.entity], &e.layer);
        }
        let shown = self.scene.show_props(set.entities.iter().map(|e| e.entity));
        eprintln!("start-up state layers: {shown} models put up");
    }

    /// Asks for the island's own vehicles near the player, once the
    /// vehicle catalogue is known, and places the ones that have loaded
    /// where the layers park them.
    fn fetch_world_vehicles(&mut self, dt: f32) {
        let (roads, traffic) = (&self.roads, &self.traffic);
        let scene = &mut self.scene;
        let (Some(world), Some(player)) = (&mut scene.world, &scene.player) else {
            return;
        };
        for v in scene.vehicles.iter_mut().filter(|v| v.id.is_none()) {
            // A gunship is put in the air where it comes in
            // ([`crate::gunships::Gunships::fly`]), a pursuit's car on the
            // road ([`crate::pursuers::Pursuers::drive`]), or is gone.
            // Nor is traffic taken away ([`RoadTraffic::resting`],
            // [`Traffic::resting`](crate::traffic::Traffic::resting)).
            if v.spot.is_some_and(|(e, _, _)| {
                e >= crate::pursuers::FIRST_ENTITY || roads.resting(e) || traffic.resting(e)
            }) {
                continue;
            }
            if let Some((entity, at, yaw)) = v.spot
                && place(
                    &mut world.physics,
                    v,
                    at,
                    yaw,
                    self.authored
                        .get(&entity)
                        .copied()
                        .map_or(Put::Rest, Put::Authored),
                )
            {
                eprintln!(
                    "island vehicle {entity:#x}: {} parked at ({:.0}, {:.0}, {:.0})",
                    v.spec.label, at.x, at.y, at.z
                );
                if let Some(id) = v.id
                    && let Some(m) = world.physics.vehicle_transform(id)
                {
                    self.just_placed.push(Watched::new(entity, id, m));
                }
            }
        }
        self.vehicle_wait -= dt;
        if self.vehicle_wait > 0.0 || !player.landed {
            return;
        }
        self.vehicle_wait = VEHICLE_LOOK;
        let Some(catalogue) = &scene.catalogue else {
            return;
        };
        if let Some(s) = &mut self.startup {
            s.poll();
        }
        // Where they may stand: the static layers the game starts with
        // (all of them if that set isn't known) and its state layers; with
        // `--mission`, the static layers the scripts have loaded so far
        // (the people's set; their state layers' vehicles are theirs).
        let (static_layers, state_layers) = match &self.startup {
            Some(Startup::Loading(_)) => return,
            Some(Startup::Ready(set)) => (Some(&set.hashes), set.entities.as_slice()),
            _ => (scene.people.state_layers.as_ref(), &[][..]),
        };

        let near = player.character.position;
        let mut wanted: Vec<(f32, Spot<'_>)> = world
            .index
            .templates
            .iter()
            .filter(|t| static_layers.is_none_or(|h| h.contains(&t.layer)))
            .map(|t| {
                let f = t.rotation * Vec3::Z;
                Spot {
                    entity: t.entity,
                    name: &t.name,
                    at: t.position,
                    yaw: f.x.atan2(f.z),
                    rotation: t.rotation,
                }
            })
            .chain(state_layers.iter().map(|e| Spot {
                entity: e.entity,
                name: &e.name,
                at: e.position,
                yaw: e.yaw,
                rotation: e.rotation,
            }))
            .filter(|t| !self.fetched.contains(&t.entity) && t.at.y > HIDDEN_BELOW)
            // One the scripts have made is theirs, not built twice.
            .filter(|t| crate::scene::layers_may_build(&scene.script_owned, t.entity))
            .filter_map(|t| {
                let d = t.at.distance(near);
                (d <= VEHICLE_REACH).then_some((d, t))
            })
            .collect();
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Traffic has its own limit.
        let traffic = &self.traffic;
        let roads = &self.roads;
        let mut placed = scene
            .vehicles
            .iter()
            .filter(|v| v.spot.is_some_and(|(e, _, _)| !traffic.owns(e)) && !roads.owns(v))
            .count();
        let mut loads = Vec::new();
        for (_, t) in wanted {
            if placed >= WORLD_VEHICLES {
                break;
            }
            let models = template_models(t.name, &world.index.template_db, &catalogue.vehicles);
            if models.is_empty() {
                continue;
            }
            self.fetched.insert(t.entity);
            placed += 1;
            eprintln!(
                "island vehicle {:#x}: {} as {}",
                t.entity, t.name, models[0].label
            );
            // A vehicle's ruin stands wrecked.
            if crate::mission::is_ruin(&world.index.template_db, t.name) {
                scene.ruins.insert(t.entity);
            }
            let crew = world.index.template_db.crew(t.name);
            self.authored.insert(t.entity, t.rotation);
            loads.push((t.entity, t.at, t.yaw, crew, models));
        }
        for (entity, at, yaw, crew, models) in loads {
            scene.load_world_vehicle(entity, at, yaw, crew, models);
        }
    }

    /// Whether the open PDA stops the game's time.
    ///
    /// From the 360 code: `SetPlayerPDAWidget` (0x82321D40) asks for the
    /// `PDA` game state, whose enter (0x82213070) sets 0x83133EEB; while it
    /// is set the frame clock (0x82217EB0, 0x82258F98) gives the game no
    /// time. It does all the same with 0x82DE698D set, the flag
    /// `Net.IsActive` (0x823283B8) answers with: online the PDA stops
    /// nothing. That our co-op, hosted or joined, is such a session is
    /// inferred.
    ///
    /// The PDA's script makes that call as it opens, which it may refuse,
    /// so its key alone stops nothing where scripts run: not until the
    /// HUD's have made the call, nor while the mission's refuse. With no
    /// such HUD the key decides (invented).
    pub fn pda_pauses(&self) -> bool {
        self.support.pda && !self.online && self.pda_open != Some(false) && !self.pda_refused
    }

    /// The part of a tick that runs while the PDA has the world stand: its
    /// key, which closes it. What is pressed here is lost; what is still held
    /// as it closes is hers at once, but for the support's menu, which wants
    /// a new press.
    ///
    /// From the 360 code: the pad's words are kept whichever layer has the
    /// pad, a press being a bit new in them (0x8225D188), and a gun starts
    /// on the held trigger (0x824352F8, 0x824354D0). So a trigger pulled
    /// here is no new pull after, for a gun that fires once a pull
    /// (inferred).
    fn pda_step(&mut self, close: bool, fire: bool) {
        let her = self.focus();
        self.support.step(
            support::Call {
                pda: close,
                ..support::Call::default()
            },
            her,
            0.0,
        );
        self.support.controls_withheld();
        // One let go here is seen after, where a vehicle's gun is stopped.
        self.combat.fire_held |= fire;
    }

    /// One fixed tick from the keyboard and mouse.
    pub fn tick(&mut self, input: &mut Input, config: &CameraConfig, mouse_look: bool, dt: f32) {
        if self.pda_pauses() {
            let mut intent = Intent::default();
            let asked = Intent::from_input(input, config, mouse_look).trigger;
            (intent.trigger.pda, intent.trigger.fire) = (asked.pda, asked.fire);
            input.clear_pressed();
            self.step(intent, dt);
            return;
        }
        if input.take_pressed(Action::ToggleFly) {
            self.toggle_fly();
        }
        if self.on_foot {
            // A context action she stands at takes the use key first.
            // (not from under the support menu, whose key it is:
            // [`Support::keeps_keys`](crate::support::Support::keeps_keys)).
            if let Some((g, _)) = &self.context
                && !self.input_locked
                && !self.cinematic
                && !self.support.keeps_keys()
                && input.take_pressed(Action::Use)
            {
                eprintln!("context: she takes the action at {g:#x}");
                self.context_taken = Some(*g);
            }
            let mut intent = Intent::from_input(input, config, mouse_look);
            // In a scene of the scripts' she stands: what was pressed is
            // read and let go, not kept for after.
            if self.cinematic {
                for a in [
                    Action::Use,
                    Action::Binoculars,
                    Action::ZoomIn,
                    Action::ZoomOut,
                    Action::SwitchWeapon,
                ] {
                    input.take_pressed(a);
                }
                self.step(Intent::default(), dt);
                return;
            }
            let toggle = input.take_pressed(Action::Binoculars);
            // Driving, the same key is the layouts' camera reset (R3).
            let driving = self
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some());
            intent.camera_reset = toggle && driving;
            intent.look_back = driving && input.held(Action::Binoculars);
            intent.view_switch = driving && input.take_pressed(Action::ViewSwitch);
            let toggle = toggle && !driving;
            // With a scoped gun in hand the binoculars' key (the pad's right
            // stick press) raises and lowers the scope instead (0x824333E0
            // → 0x8243AC38 with the gun's scope record).
            let scoped = self.combat.scope().is_some();
            let zoom = i32::from(input.take_pressed(Action::ZoomIn))
                - i32::from(input.take_pressed(Action::ZoomOut));
            let mut switch = input.take_pressed(Action::SwitchWeapon);
            // With the PDA open the bumpers (throw and switch) are its own:
            // the console cheats' codes are typed with them.
            if self.support.pda {
                switch = false;
                intent.trigger.throw = false;
                intent.trigger.throw_held = false;
            }
            if self.binoculars(toggle && !scoped, zoom, switch, &mut intent, dt) {
                self.step(intent, dt);
                return;
            }
            self.aim_lens(&mut intent, toggle && scoped, zoom, dt);
            let driving = self
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some());
            match switch_weapon(switch, driving, self.combat.weapon, self.combat.vehicle_gun) {
                Some(Switched::VehicleGun(gun)) => {
                    self.combat.vehicle_gun = gun;
                    eprintln!(
                        "vehicle: {} chosen",
                        if gun == 1 { "machine gun" } else { "main gun" }
                    );
                }
                Some(Switched::Hands(w)) if intent.trigger.select.is_none() => {
                    intent.trigger.select = Some(w);
                }
                _ => {}
            }
            self.step(intent, dt);
        } else {
            if let Some(p) = self.scene.player.as_mut() {
                p.binoculars = None;
            }
            self.camera.update(input, config, mouse_look, dt);
            self.step(Intent::default(), dt);
        }
    }

    /// Her gun's lens ([`m2_engine::weapons::CameraFeel`]): aiming on foot,
    /// the view narrows to its `CrouchFov` share and her look slows to its
    /// `CrouchYawSpeed` and `CrouchPitchSpeed`; else it widens back to its
    /// `FOV` (1 on every gun). The lens eases there at [`LENS_EASE`] a
    /// second (invented). A gun with a scope (`WeaponScope`) looks through
    /// it instead, aiming: the 360's binocular camera with the scope's
    /// zoom (its `Binoculars` state with the scope's record, 0x824366CC),
    /// the wheel a zoom-in or zoom-out press, each round she fires kicking
    /// it ([`m2_engine::binocular_camera::BinocularCamera::kick`]), with the
    /// game's scope screen up (the binocular screen with `bSniper`).
    /// `press` (the binoculars' key with a scoped gun in hand) raises and
    /// lowers it, as the 360's right stick press does ([`scope_next`]).
    pub fn aim_lens(&mut self, intent: &mut Intent, press: bool, zoom: i32, dt: f32) {
        let feel = self.combat.camera_feel();
        let scope = self.combat.scope();
        let reloading = self.combat.reloading();
        let busy = self.support.busy() || self.support.pda;
        let fired = self.combat.fired.total();
        let shots = fired.saturating_sub(std::mem::replace(&mut self.scope_fired, fired));
        let Some(player) = self.scene.player.as_mut() else {
            return;
        };
        let aiming = player.aiming && player.driving.is_none();
        let free = player.driving.is_none() && !player.down && player.landed && !busy;
        let up = player.scope.map(|b| b.camera.params);
        player.scope = match scope_next(scope, up, press, free, reloading) {
            ScopeNext::Keep => player.scope,
            ScopeNext::Down => {
                if up.is_some() {
                    eprintln!("scope: down");
                }
                None
            }
            ScopeNext::Up(params) => {
                eprintln!(
                    "scope: up at {}x ({}x..{}x, x{} a step, continuous {})",
                    params.start, params.min, params.max, params.rate, params.continuous
                );
                Some(crate::binoculars::Binoculars::with(
                    params,
                    player.yaw,
                    player.aim_forward().y.clamp(-1.0, 1.0).asin(),
                ))
            }
        };
        if let Some(b) = &mut player.scope {
            for _ in 0..shots {
                self.scope_draw = self
                    .scope_draw
                    .wrapping_mul(0x0019_660D)
                    .wrapping_add(0x3C6E_F35F);
                b.camera
                    .kick((self.scope_draw >> 8) as f32 / (1u32 << 24) as f32);
            }
            b.step([intent.look.x, intent.look.y], 0.0, zoom, dt);
            intent.look = Default::default();
        }
        player.lens = lens_step(player.lens, feel, aiming, dt);
        // Her aim is the scope's line: the reticle's lift, by the lens as
        // it is now, taken off her pitch
        // ([`crate::player::Player::aim_forward`]).
        if let Some((yaw, pitch)) = player.scope.as_ref().map(|b| b.camera.view_angles()) {
            player.yaw = yaw;
            player.pitch = pitch - player.reticle_lift();
        }
        if let Some(f) = feel.filter(|_| aiming) {
            intent.look.x *= f.aim_look[0];
            intent.look.y *= f.aim_look[1];
        }
    }

    /// The binocular camera's depth of field (binoculars or scope,
    /// [`m2_engine::binocular_camera`]): its focus from the last view ray's
    /// hit, then this frame's ray, out to
    /// [`m2_engine::binocular_camera::AIM_RANGE`], read on the next.
    /// The camera's focus is the view's own while it is up
    /// ([`Self::binocular_lens_focus`]).
    pub fn binocular_rays(&mut self) {
        use m2_engine::binocular_camera::AIM_RANGE;
        let Some(world) = self.scene.world.as_ref() else {
            return;
        };
        let Some(player) = self.scene.player.as_mut().filter(|p| p.driving.is_none()) else {
            return;
        };
        let feet = player.character.position;
        for b in [&mut player.binoculars, &mut player.scope]
            .into_iter()
            .flatten()
        {
            let eye = b.camera.eye(feet, false);
            b.camera.update_focus(eye);
            let ahead = b.camera.forward();
            let hit = world.physics.cast_ray(eye, ahead, AIM_RANGE);
            b.camera.aim_hit(hit.map(|(d, _)| eye + ahead * d));
        }
    }

    /// The focus the binocular camera gives the view while it is up
    /// (binoculars or scope), else `None`: the camera's own.
    pub fn binocular_lens_focus(&self) -> Option<[f32; 5]> {
        let p = self.scene.player.as_ref().filter(|p| p.driving.is_none())?;
        p.binoculars.or(p.scope).map(|b| b.camera.focus)
    }

    /// Her binoculars ([`crate::binoculars`]): `toggle` puts them up or
    /// down, `zoom` steps their zoom (the wheel) and `switch` steps it up
    /// and round (Tab, the pad's right bumper). They come up only on
    /// foot, standing, with no support call or PDA in hand, and go down
    /// when that changes or the support menu or PDA is asked for. While
    /// they are up she stands and only looks, slower by the zoom: `intent`
    /// is cut down to that, and true is returned.
    fn binoculars(
        &mut self,
        toggle: bool,
        zoom: i32,
        switch: bool,
        intent: &mut Intent,
        dt: f32,
    ) -> bool {
        let busy = self.support.busy() || self.support.pda;
        let Some(player) = self.scene.player.as_mut() else {
            return false;
        };
        let free = player.driving.is_none() && !player.down && player.landed && !busy;
        let wanted = intent.trigger.support || intent.trigger.pda;
        player.binoculars = match player.binoculars {
            Some(_) if toggle || !free || wanted => None,
            None if toggle && free => Some(Binoculars::up(player.yaw, player.pitch)),
            b => b,
        };
        let Some(b) = &mut player.binoculars else {
            return false;
        };
        // The 360's binocular camera turns the view
        // ([`m2_engine::binocular_camera`]); the movement's up-down zooms.
        let _ = switch;
        b.step([intent.look.x, intent.look.y], intent.movement.y, zoom, dt);
        player.yaw = b.camera.yaw;
        player.pitch = b.camera.pitch;
        *intent = Intent::default();
        true
    }

    /// The scripts moved her. From the 360 code, a move is only a move:
    /// `Object.SetPosition` (0x8232F2D8 -> 0x8232F1D8) sets the object's
    /// transform and its body's, with no test of how far it went and no
    /// change of game state. The loading screen over a move is the
    /// scripts' own `Net.SetLoadingScreen(true)` (0x8232DB28), which the
    /// teleport helper and the HQ and briefing modules call before one
    /// (`Command::LoadingScreen`).
    pub fn teleported(&mut self) {
        self.placements = self.placements.wrapping_add(1);
    }

    /// What near her is still loading: the island-wide tiles, its
    /// vehicles, the props near her and the world's pieces (the new game's
    /// cover and the loading screen's wipe back wait for none,
    /// [`crate::cover`], [`crate::loading`]).
    pub fn loads_left(&self) -> crate::loading::Loads {
        let counts = self.scene.props.counts();
        let (tiles, pieces) = self.scene.world.as_ref().map_or((0, 0), |w| {
            let s = w.stats();
            let tiles = w.index.tiles.len().saturating_sub(s.tiles + s.failed);
            (tiles, s.pending)
        });
        crate::loading::Loads {
            tiles,
            vehicles: self.scene.vehicles_loading(),
            pieces,
            props: counts.loading + counts.waiting_near,
        }
    }

    /// She stands (landed, or seated in a vehicle), for the cover.
    pub fn standing(&self) -> bool {
        self.scene
            .player
            .as_ref()
            .is_some_and(|p| p.landed || p.driving.is_some())
    }

    /// Whether anything of the place she is in still loads: the props
    /// near her, the world's pieces, or any vehicle's or person's model.
    /// For the scripts' streaming wait: from the 360 code (0x8220F0D0) it
    /// lasts while the resource manager has anything waiting or under way,
    /// of whatever kind.
    pub fn place_loading(&self) -> bool {
        let counts = self.scene.props.counts();
        counts.loading + counts.waiting_near > 0
            || self
                .scene
                .world
                .as_ref()
                .is_some_and(|w| w.stats().pending > 0)
            || self.models_loading()
    }

    /// Whether any vehicle's or person's model is on its way.
    pub fn models_loading(&self) -> bool {
        self.scene.vehicles_loading() || self.scene.models_coming() > 0
    }

    /// The scripts' loading screen, `dt` seconds on: theirs to take down,
    /// and logged once past [`SCREEN_STUCK`].
    fn arrive(&mut self, dt: f32) {
        let Some(t) = &mut self.arrival else { return };
        let before = *t;
        *t += dt;
        if before < SCREEN_STUCK && *t >= SCREEN_STUCK {
            eprintln!("arrival: STUCK: the scripts' loading screen is still up after {t:.1} s");
        }
    }

    /// What lives near the player, for measuring against the footage: the
    /// vehicles moving within 150 m (and of them, the road traffic's), and
    /// the people standing within 100 m (fighting or not).
    pub fn life_census(&self) -> String {
        let focus = self.focus();
        let near = |p: m2_math::glam::Vec3, d: f32| {
            m2_math::glam::Vec2::new(p.x - focus.x, p.z - focus.z).length() < d
        };
        let (mut moving, mut road) = (0, 0);
        if let Some(world) = &self.scene.world {
            for v in &self.scene.vehicles {
                let Some(id) = v.id.filter(|_| !v.wrecked) else {
                    continue;
                };
                let Some(m) = world.physics.vehicle_transform(id) else {
                    continue;
                };
                if near(m.w_axis.truncate(), 150.0) && world.physics.vehicle_speed(id) > 2.0 {
                    moving += 1;
                    road += usize::from(self.roads.owns(v));
                }
            }
        }
        let people = &self.scene.people.npcs;
        let about = people
            .iter()
            .filter(|n| n.alive && near(n.character.position, 100.0));
        let soldiers = about.clone().filter(|n| n.soldier).count();
        let others = about.count() - soldiers;
        let zone = self.scene.world.as_ref().and_then(|w| {
            let people = &self.scene.people;
            let zones = w
                .index
                .zones
                .iter()
                .filter(|z| people.layer_in(Some(z.layer)));
            m2_engine::population::zone_at(zones, focus.x, focus.z)
        });
        let zone = zone.map_or("none".to_owned(), |z| {
            format!("{} ({} vehicles, {} people)", z.name, z.vehicles, z.people)
        });
        format!(
            "{moving} vehicles moving within 150 m ({road} road traffic), {others} people within 100 m not fighting, {soldiers} soldiers; zone {zone}"
        )
    }

    /// Counts the save icon's time down: with the world's tick, and by
    /// itself while the world waits (the pause menu, photo mode). From the
    /// 360 code: its save steps, which end the saving notice, run in the
    /// Pause state as in play (0x8239D398, called from 0x8220E440).
    pub fn count_save_icon(&mut self, dt: f32) {
        self.save_icon = (self.save_icon - dt).max(0.0);
    }

    /// One fixed tick with `intent` for the player (ignored while flying).
    pub fn step(&mut self, intent: Intent, dt: f32) {
        self.forget_reused();
        self.scene.count_tick();
        self.count_save_icon(dt);
        if let Some(p) = self.scene.player.as_mut() {
            p.keep_lens(self.lens.0, self.lens.1);
        }
        if let Some((every, run, since)) = &mut self.census {
            *run += dt;
            *since += dt;
            if *since >= *every {
                *since = 0.0;
                let run = *run;
                eprintln!("life at {run:.0} s: {}", self.life_census());
            }
        }
        let mut lap = std::time::Instant::now();
        let mut split = |name: &'static str| {
            crate::spans::add(name, lap.elapsed());
            lap = std::time::Instant::now();
        };
        // No game time while the scripts wait for the streaming, or with
        // the PDA open.
        self.pda_paused = self.pda_pauses();
        let game_dt = if self.stopped || self.pda_paused {
            0.0
        } else {
            dt
        };
        self.update_sky(game_dt);
        let focus = self.focus();
        self.moving.update(&mut self.scene, focus, game_dt);
        self.startup_props();
        split("game: moving");
        self.fetch_world_vehicles(dt);
        // What stands on a just-placed vehicle's bed loses its collision
        // before the vehicle's first step ([`hold_goods_on_beds`]).
        self.look_up_beds();
        if let Some(world) = self.scene.world.as_mut() {
            let beds: Vec<Option<Vec3>> = self
                .scene
                .vehicles
                .iter()
                .map(|v| self.beds.get(&v.spec.model).copied().flatten())
                .collect();
            hold_goods_on_beds(
                &mut world.physics,
                &mut self.scene.props,
                &self.scene.vehicles,
                &beds,
            );
        }
        self.arrive(dt);
        // The place she was put in streams in: no game time passes
        // (0x83133EEB), for her or anyone.
        if self.stopped {
            self.support.controls_withheld();
            return;
        }
        if self.pda_paused {
            // Not from under a dialog box, which has the keys.
            let close = intent.trigger.pda && !self.dialog_up;
            self.pda_step(close, intent.trigger.fire);
            return;
        }
        // What she is asked before anything takes it from her, for the log
        // ([`crate::hands`]).
        let asks_to_walk = intent.walking().length() > 0.5;
        // In a scene an open support menu or view still has its keys
        // ([`Support::keeps_keys`]); `call_support` leaves her none.
        let scene = self.cinematic && !self.support.keeps_keys();
        let withheld = self.input_locked || self.dialog_up || scene || self.boarding.is_some();
        let intent = if self.input_locked || self.dialog_up || scene {
            Intent::default()
        } else {
            intent
        };
        // Getting in or out by the clips she only looks about.
        let intent = if self.boarding.is_some() {
            Intent {
                look: intent.look,
                ..Intent::default()
            }
        } else {
            intent
        };
        // The road traffic comes on foot and at the wheel alike, as the
        // traffic zone there says, as do the passers-by.
        if self.scene.player.as_ref().is_some_and(|p| p.landed) {
            let focus = self.focus();
            let layers = self.scene.people.state_layers.clone();
            let layer_in = |l: u32| layers.as_ref().is_none_or(|set| set.contains(&l));
            if let Some(world) = &self.scene.world {
                self.scene
                    .people
                    .set_authored_relations(&world.index.template_db.relations);
                if self.scene.people.layer_anchors.len() != world.index.anchors.len() {
                    self.scene.people.layer_anchors = world.index.anchors.clone();
                    self.scene.people.layer_anchor_resets = world.index.anchor_resets.clone();
                }
                self.scene.people.set_chatter(&world.index.template_db);
                if self.combat.rider_aims.is_empty() {
                    self.combat.rider_aims = world.index.template_db.fighter_aims();
                }
                self.scene.people.her_word =
                    Some(m2_assets::name_hash(self.scene.hero.base_template()));
                if self.scene.people.spawner_slots.len() != world.index.spawner_slots.len() {
                    self.scene.people.spawner_slots = world.index.spawner_slots.clone();
                }
                if self.scene.people.squads.len() != world.index.squads.len() {
                    self.scene.people.squads = world.index.squads.clone();
                }
                let zones = world.index.zones.iter().filter(|z| layer_in(z.layer));
                // While a pursuit is on, no passer-by comes out
                // (0x82266090: the people wanted is 0); those out stay.
                let pursuit = !self.scene.people.pursuit.is_empty();
                self.scene.people.walker_cap = walker_cap(
                    m2_engine::population::zone_at(zones, focus.x, focus.z),
                    pursuit,
                );
            }
            // The layers' vehicle spawners, once theirs are known to hold
            // off or not. While she plays, walking or in a vehicle
            // ([`Game::on_foot`] is off only for the free camera).
            if self.on_foot {
                let assaults = &self.assaults;
                self.traffic
                    .spawn(&mut self.scene, focus, |i| assaults.holds(i), dt);
            }
            // Her camera, as the upkeep measures and sees from it.
            let (fov, aspect) = self.lens;
            let view = self.view(fov, aspect);
            let viewer = m2_engine::road_population::Viewer {
                at: view.eye(),
                look: (-view.view.inverse().z_axis.truncate()).normalize_or(Vec3::Z),
                view_proj: view.projection * view.view,
            };
            self.roads
                .spawn(&mut self.scene, focus, Some(viewer), layer_in, dt);
        }
        let intent = self.call_support(intent, dt);
        if withheld {
            self.support.controls_withheld();
        }
        if let Some(now) = crate::hands::Hands::of(self) {
            let still = asks_to_walk
                .then(|| crate::hands::Still::of(self))
                .flatten();
            let lines = [self.hands.step(now, dt), self.hands.held(now, still, dt)];
            for line in lines.into_iter().flatten() {
                eprintln!("{line}");
            }
        }
        split("game: arrival");
        // The use key at what lies within reach: taken with the fight's.
        let mut taking = false;
        let scene = &mut self.scene;
        // The models the layers put up near her, still loading: with
        // nothing yet under where the scripts put her, she waits for them.
        // The PMC's interior, 100 m over the mountain, loads after the
        // ground under it (playtest 5: put there after the villa, she
        // landed on the mountain below and saw the hall overhead).
        let props = scene.props.counts();
        let models_coming = props.loading + props.waiting_near > 0;
        // The camera's auto-look candidates as she aims in (0x824C42E0):
        // the people's points 0.875 m up within the view's cone, with a
        // clear line from the eye ([`Player::auto_look`]).
        if let (Some(world), Some(p)) = (&scene.world, scene.player.as_mut()) {
            // The held gun's aim-assist set (0x824C3E98); none known: 0.
            let held = match self.combat.weapon {
                crate::combat::Weapon::Rifle => self.combat.rifle.name.as_str(),
                crate::combat::Weapon::Rpg => "RPG",
                crate::combat::Weapon::GrenadeLauncher => "Grenade Launcher",
            };
            p.assist_set = world.index.template_db.aim_assist_set(held).unwrap_or(0);
            let eye = p.eye();
            let view = p.camera_forward();
            p.look_targets = scene
                .people
                .npcs
                .iter()
                .enumerate()
                .filter(|(_, n)| n.alive && n.landed)
                .map(|(i, n)| {
                    let id = n.spawn.unwrap_or(i as u32 | 0x8000_0000);
                    let at = n.character.position + m2_math::glam::Vec3::Y * 0.875;
                    (id, at, n.character.velocity)
                })
                .filter(|&(_, t, _)| (t - eye).normalize_or_zero().dot(view) > 0.95)
                .filter(|&(_, t, _)| {
                    let d = t - eye;
                    let far = d.length() - 0.5;
                    far <= 0.0
                        || world
                            .physics
                            .cast_ray(eye, d.normalize_or_zero(), far)
                            .is_none()
                })
                .collect();
        }
        if let Some(world) = &mut scene.world {
            let streaming = world.stats().pending > 0;
            let physics = &mut world.physics;
            let her = scene.player.as_mut().filter(|_| self.on_foot);
            scene
                .people
                .make_solid(physics, her.and_then(|p| solid_hero(p, &self.boarding)));
            let player = scene.player.as_mut().filter(|_| self.on_foot);
            if let Some(player) = player {
                player.streaming = streaming;
                player.models_coming = models_coming;
                self.park_wait -= dt;
                let waiting = scene.vehicles.iter().any(parkable);
                if player.landed && waiting && self.park_wait <= 0.0 && self.park_tries < PARK_TRIES
                {
                    // Each look can cast thousands of rays: not every tick.
                    self.park_wait = 0.5;
                    self.park_tries += 1;
                    park(physics, &mut scene.vehicles, player, self.park_tries);
                }
                // A boarding nothing plays ends as the use key used to:
                // she is in, or out at the door. One for a vehicle she is
                // not in any more is dropped.
                if let Some(b) = &mut self.boarding
                    && (player.driving != Some(b.vehicle) || b.age(dt))
                {
                    let b = self.boarding.take().expect("a boarding");
                    if b.exiting && player.driving == Some(b.vehicle) {
                        eprintln!("boarding: no clip played: she gets out at once");
                        get_out(physics, &scene.vehicles[b.vehicle], b.seat, player);
                        self.ride = None;
                    }
                }
                // In by a boarding entrance and seated (her clips done): the
                // 360 puts her straight back out of that seat by its exit
                // (0x822A0C30 -> 0x822A1280), onto the boat's deck, where
                // she walks to the wheel (the sweep's GurCon003 climbed
                // into the Piranha from the water and sat as a passenger).
                if let Some((i, seat)) = self.onto_deck
                    && self.boarding.is_none()
                {
                    self.onto_deck = None;
                    if player.driving == Some(i)
                        && let Some(v) = scene.vehicles.get(i)
                    {
                        // Where she sits: 0x822A0C30 calls 0x822A1280 with
                        // its second argument 0, which skips putting her at
                        // the exit entrance (0x823F8370 -> 0x823F8178), so
                        // she stands up where the seat is (the Piranha's
                        // boarding seats are on its deck, 0.9 m up; their
                        // exits are by the water), not at the exit
                        // entrance ([`Player::stand_up_aboard`]). She is
                        // put down on the deck under that spot, which is
                        // its `PHY2` deck mesh (1.06 m up), not the outer
                        // hull over it (1.55 m, rounded), which a person
                        // goes through on a boat ([`m2_engine::vehicle::Walk`]).
                        let place = seat_place(physics, v, seat);
                        eprintln!(
                            "boarding: aboard the {} by a boarding entrance: up out of the seat at {place:.2?}",
                            v.spec.label
                        );
                        match place {
                            Some((at, facing)) => {
                                player.stand_up_aboard(physics, at, facing);
                                self.deck_watch = Some((i, 0.0));
                            }
                            None => get_out(physics, v, seat, player),
                        }
                        self.ride = None;
                    }
                }
                // Up out of the seat, whether she stays on the deck: said
                // once, for the game check.
                if let Some((i, t)) = self.deck_watch.as_mut()
                    && let Some(v) = scene.vehicles.get(*i)
                {
                    *t += dt;
                    let on =
                        v.id.and_then(|id| physics.vehicle_transform(id))
                            .map(|m| m.inverse().transform_point3(player.character.position).y);
                    if let Some(verdict) = deck_verdict(
                        *t,
                        player.swimming(),
                        player.character.grounded,
                        on,
                        player.driving.is_some(),
                    ) {
                        eprintln!(
                            "boarding: {:.1} s after standing up aboard the {}: {verdict} (her feet {:.2?} m up on it)",
                            *t, v.spec.label, on
                        );
                        self.deck_watch = None;
                    }
                } else {
                    self.deck_watch = None;
                }
                // Out of the vehicle the use key seated her in, or in
                // another one, her seat is forgotten.
                if self.ride.is_some_and(|(i, _)| player.driving != Some(i)) {
                    self.ride = None;
                }
                // On a ladder the climb takes the stick, and the use and
                // jump keys let go.
                let climbing = self.climb.is_some();
                if let Some(c) = self.climb.as_mut() {
                    let let_go = intent.use_pressed || intent.jump;
                    let floor = crate::ladders::floor_under(
                        physics,
                        c.climb.feet(&c.moves),
                        c.climb.floor_probe(),
                    );
                    // The stage clip's `Complete`, when her rig plays it.
                    let clip = c.climb.clip();
                    let complete = player.model.as_mut().and_then(|(_, rig)| {
                        let has = rig.clips.iter().any(|k| k.hash == clip);
                        let done = std::mem::take(&mut rig.completed);
                        has.then_some(done)
                    });
                    match c.tick(intent.movement.y, let_go, floor, complete, dt) {
                        Some(off) => {
                            let (m2_engine::ladder::Off::Stepped(at)
                            | m2_engine::ladder::Off::LetGo(at)) = off;
                            eprintln!("ladder: she gets off at rung {} ({off:?})", c.climb.rung);
                            // Where the clip leaves her, or where she let
                            // go: her body stands or falls from there.
                            player.ladder = None;
                            player.character.position = at;
                            player.character.velocity = Vec3::ZERO;
                            self.climb = None;
                        }
                        None => player.ladder = Some(c.pose()),
                    }
                }
                // The bail-out prompt's clock (0x8242E7A0), and gone
                // once she is out (0x8242E730).
                if player.driving.is_none() {
                    self.exit_confirm.clear();
                } else if self.exit_confirm.tick(dt) {
                    eprintln!("exit prompt: taken back");
                }
                if intent.use_pressed && !climbing {
                    // A gun lying within her reach, which the key takes:
                    // what she walks over takes no key.
                    let lying_gun = offered_gun(
                        &world.index.template_db,
                        &self.combat,
                        &scene.flights,
                        player.character.position,
                    )
                    .map(|l| l.at);
                    // The emplaced gun she would man, if nothing nearer
                    // takes the key.
                    let manning = (player.driving.is_none()
                        && self.combat.manned.is_none()
                        && lying_gun.is_none())
                    .then(|| {
                        self.placed.in_search(
                            &scene.props,
                            &world.index.template_db,
                            player.character.position,
                            player.eye(),
                            player.camera_forward(),
                        )
                    })
                    .flatten();
                    // Its seat data: got on through its entrance as a
                    // vehicle is (gathered and picked with theirs, and the
                    // ladders'), manned from its seat's hardpoint, turned
                    // and tilted within its seat's `Turret`.
                    let points = manning.as_ref().and_then(|m| m.1);
                    let her = player.character.position;
                    let manning = manning.map(|(mut m, _)| {
                        m.barrel = crate::placed::barrel(scene.source.as_mut(), &scene.props, &m);
                        let Some(p) = points else {
                            return m;
                        };
                        if let Some(t) = p.turret {
                            m.yaw = t.yaw;
                            m.pitch = t.pitch;
                            m.turret =
                                crate::placed::turret(scene.source.as_mut(), &scene.props, &m, t);
                            if m.turret.is_none() {
                                eprintln!(
                                    "placed: emplaced gun {:#x}: its turret's bones are not on its model: it doesn't turn",
                                    m.entity
                                );
                            }
                        }
                        m.seat = Some(p.seat);
                        m.seat_link = Some(p.seat_link);
                        m
                    });
                    let gun = points.map(|p| m2_engine::seats::Candidate {
                        vehicle: EMPLACED,
                        distance_sq: her.distance_squared(p.entrance),
                        use_distance: p.use_distance,
                        upright: true,
                        offered: true,
                    });
                    let ends = if player.driving.is_none() {
                        self.ladders.gathered(
                            &world.index,
                            &world.destroyed,
                            scene.source.as_mut(),
                            her,
                            player.eye(),
                            player.camera_forward(),
                        )
                    } else {
                        Vec::new()
                    };
                    let picked = entrance_pick(
                        physics,
                        &scene.vehicles,
                        (&self.hijack_only, &self.unusable),
                        player,
                        self.last_vehicle,
                        &ends,
                        gun,
                    );
                    // Without seat data the gun comes before any vehicle
                    // (the alpha's former rule); with it, if it is the
                    // nearest entrance.
                    let man_it = manning.is_some()
                        && (gun.is_none() || picked.is_some_and(|(i, _)| i == EMPLACED));
                    // Locked in place by a script: no entrance (0x82432F68
                    // gathers none without +0x44D).
                    let may_enter = self.seat_locks[0];
                    if !may_enter && (manning.is_some() || picked.is_some()) {
                        eprintln!("use: getting in is locked (Player.SetSeatMovementLocks)");
                    }
                    let manning = manning.filter(|_| man_it && may_enter);
                    let picked = picked.filter(|&(i, _)| i != EMPLACED && may_enter);
                    // A blocked entrance: the use key does nothing there
                    // (0x824333E0 asks 0x8229ADE8 before getting in).
                    let picked = picked.filter(|&(i, e)| {
                        let blocked =
                            i < LADDER && entrance_blocked(physics, &scene.vehicles[i], e, her);
                        if blocked {
                            eprintln!("use: the entrance is blocked");
                        }
                        !blocked
                    });
                    self.use_picked = Some(picked.map(|(i, _)| i));
                    // Of a gun lying there (or else an emplaced gun) and a
                    // vehicle's entrance, the one she faces
                    // ([`crate::action_prompt::faced`], 0x82432CF0).
                    let near = lying_gun.or(manning.as_ref().map(|m| m.pivot));
                    let car = picked
                        .filter(|&(i, _)| i < LADDER)
                        .and_then(|(i, e)| entrance_place(physics, &scene.vehicles[i], e));
                    let to_car = match (near, car) {
                        (Some(n), Some(c)) => {
                            crate::action_prompt::faced(
                                player.eye(),
                                player.camera_forward(),
                                her,
                                &[n, c],
                            ) == Some(1)
                        }
                        _ => false,
                    };
                    if to_car {
                        eprintln!("use: she faces the vehicle, not what lies by her");
                    }
                    let manning = manning.filter(|_| !to_car);
                    match player.driving {
                        // Kept in by a script: no exit asked (0x8242E7A0
                        // reads +0x44E before the bail-out prompt).
                        Some(_) if !self.seat_locks[1] => {
                            eprintln!("use: getting out is locked (Player.SetSeatMovementLocks)");
                        }
                        // Out over deep water she swims (`Player::update_swim`).
                        // A helicopter up high asks first (0x8242FA70).
                        Some(i)
                            if !self.exit_confirm.press(
                                scene.vehicles[i].spec.is_helicopter(),
                                height_above(physics, &scene.vehicles[i]),
                            ) =>
                        {
                            eprintln!(
                                "exit prompt: the {} is up high: press again to bail out",
                                scene.vehicles[i].spec.label
                            );
                        }
                        Some(i) => {
                            let seat = self.ride.filter(|r| r.0 == i).map(|r| r.1);
                            match animated_exit(physics, &scene.vehicles[i], seat) {
                                // By the clips: out when they end.
                                Some(entrance) => {
                                    eprintln!(
                                        "boarding: she gets out of the {} by the clips \
                                         (seat {seat:08x?}, entrance {entrance:08x?})",
                                        scene.vehicles[i].spec.label
                                    );
                                    self.boarding =
                                        Some(crate::boarding::Boarding::exit(i, seat, entrance));
                                }
                                None => match crawl_exit(physics, &scene.vehicles[i], seat) {
                                    Some(way) => {
                                        eprintln!(
                                            "crawl: she crawls out of the {}, {:.1} m",
                                            scene.vehicles[i].spec.label,
                                            way.from.distance(way.to)
                                        );
                                        self.boarding =
                                            Some(crate::boarding::Boarding::crawl(i, seat, way));
                                    }
                                    None => {
                                        get_out(physics, &scene.vehicles[i], seat, player);
                                        self.ride = None;
                                    }
                                },
                            }
                        }
                        // Off the emplaced gun she mans.
                        None if self.combat.manned.is_some() => {
                            if let Some(m) = self.combat.manned.take() {
                                eprintln!(
                                    "placed: she leaves the emplaced gun {:#x} with {} rounds",
                                    m.entity, m.rounds
                                );
                                scene.props.set_turned(m.entity, None);
                            }
                        }
                        // A gun lying within reach before any vehicle.
                        None if !to_car && lying_gun.is_some() => taking = true,
                        // An emplaced gun.
                        None if manning.is_some() => {
                            let Some(m) = manning else { unreachable!() };
                            eprintln!(
                                "placed: she mans {} ({:#x}) at {:.1}: {} ({} rounds, {:.0} a \
                                 minute), turning {:.0}..{:.0} and tilting {:.0}..{:.0} degrees",
                                world
                                    .index
                                    .template_db
                                    .names
                                    .get(&m.template)
                                    .map_or("?", String::as_str),
                                m.entity,
                                m.pivot,
                                m.weapon.name,
                                m.rounds,
                                m.weapon.rate_of_fire,
                                m.yaw.0.to_degrees(),
                                m.yaw.1.to_degrees(),
                                m.pitch.0.to_degrees(),
                                m.pitch.1.to_degrees()
                            );
                            // At its seat (else behind it), facing the way
                            // it does.
                            player.facing = m.facing;
                            let feet = player.character.position.y;
                            player.character.position = match m.seat {
                                Some(s) => s.with_y(feet),
                                None => crate::placed::stand_behind(m.pivot, m.facing, feet),
                            };
                            self.combat.manned = Some(m);
                        }
                        None => {
                            // A ladder's end, nearer than any vehicle's
                            // entrance.
                            let reach = picked
                                .and_then(|(i, _)| i.checked_sub(LADDER))
                                .and_then(|j| ends.get(j).copied());
                            let picked = picked.filter(|&(i, _)| i < LADDER);
                            if let Some(r) = reach {
                                let c = crate::ladders::Climbing::start(
                                    r,
                                    crate::ladders::moves(player),
                                );
                                eprintln!(
                                    "ladder: she gets on {} at the {} of object {} ({:.1} m, \
                                     {} rungs, from rung {})",
                                    world
                                        .index
                                        .template_db
                                        .names
                                        .get(&world.index.objects[r.object].template)
                                        .map_or("?", String::as_str),
                                    if r.top { "top" } else { "bottom" },
                                    r.object,
                                    r.ladder.length(),
                                    r.ladder.rungs(&c.moves),
                                    c.climb.rung
                                );
                                player.off_foot();
                                player.ladder = Some(c.pose());
                                self.climb = Some(c);
                            }
                            let db = &world.index.template_db;
                            // The seat the entrance gives her.
                            let boarding = picked.and_then(|(i, entrance)| {
                                let v = &scene.vehicles[i];
                                let labels = db.vehicle_labels_for(&v.spec.label, v.spec.model);
                                let b = crate::ride::board(
                                    crate::ride::Ride::of(v),
                                    entrance,
                                    crate::ride::car_or_truck(&labels),
                                    &scene.people,
                                );
                                log_entry(physics, v, player, entrance, b.as_ref());
                                Some((i, b?, entrance))
                            });
                            // Carrying a prisoner, she doesn't get in: the use
                            // key at an entrance with a free seat stows them
                            // there (`StowHvt`, 0x824333E0), else does nothing.
                            let boarding = match boarding {
                                Some((i, _, entrance)) if player.carrying => {
                                    let v = &scene.vehicles[i];
                                    self.stow =
                                        crate::ride::stow_seat(crate::ride::Ride::of(v), entrance)
                                            .map(|seat| (i, seat));
                                    eprintln!("enter: she stows her prisoner: {:?}", self.stow);
                                    None
                                }
                                other => other,
                            };
                            // Swimming 3 m or more off a dive entrance, she
                            // dives for it (0x8229F890).
                            let dive = boarding.as_ref().and_then(|(i, _, entrance)| {
                                let v = &scene.vehicles[*i];
                                let e = (*entrance)?;
                                let local = v.spec.entrance_at(e)?;
                                let at = physics.vehicle_transform(v.id?)?;
                                let p = v.spec.seating.as_deref()?.entrance(e)?.params;
                                let her = player.character.position;
                                let flat = (at.transform_point3(local) - her).with_y(0.0).length();
                                m2_engine::seats::dives(
                                    &p,
                                    player.swimming(),
                                    afloat(physics, v, at),
                                    flat,
                                )
                                .then(|| {
                                    eprintln!(
                                        "enter: she dives for the {} from {flat:.2} m",
                                        v.spec.label
                                    );
                                    her
                                })
                            });
                            player.driving = boarding.as_ref().map(|(i, _, _)| *i);
                            if let Some((i, b, entrance)) = &boarding {
                                self.last_vehicle = Some(*i);
                                // By the clips, through the entrance she took, for
                                // the seat it gave her (before any slide over).
                                if scene.vehicles[*i].spec.seating.is_some() {
                                    let mut boarding = crate::boarding::Boarding::enter(
                                        *i,
                                        b.slid_from.or(b.seat),
                                        *entrance,
                                    );
                                    boarding.transfer_to = b.seat.filter(|_| b.slid_from.is_some());
                                    boarding.dive =
                                        dive.map(|from| (from, m2_engine::seats::DIVE_TIME));
                                    self.boarding = Some(boarding);
                                }
                                self.ride = b.seat.map(|s| (*i, s));
                                self.slid_from = b.slid_from;
                                let v = &scene.vehicles[*i];
                                self.onto_deck = crate::ride::boards_onto_deck(
                                    crate::ride::Ride::of(v),
                                    *entrance,
                                )
                                .then_some((*i, b.seat));
                                self.combat.seat = crate::ride::armed_index(
                                    crate::ride::Ride::of(v),
                                    b.seat,
                                    &combat::armed_seats(v),
                                );
                            }
                            // Seated: she no longer waits to land (people
                            // wait on that, and she may have hopped out and
                            // back in before the ground streamed).
                            if let Some((i, b, boarded_by)) = boarding {
                                player.landed = true;
                                let v = &mut scene.vehicles[i];
                                let door = crate::ride::taken_through_door(
                                    crate::ride::Ride::of(v),
                                    boarded_by,
                                    &b,
                                );
                                self.robbed = door.then_some(i);
                                let (ours, scripts) = crate::ride::split_script_seats(
                                    crate::ride::Ride::of(v),
                                    v.guid,
                                    &self.script_seats,
                                    b.out,
                                );
                                self.taken = v.guid.map(|g| (g, scripts));
                                let out = crate::ride::empty_seats(&mut v.crew, &ours);
                                if !out.is_empty() {
                                    eprintln!(
                                        "hijack: she takes the {} from {} rider(s)",
                                        v.spec.label,
                                        out.len()
                                    );
                                }
                                let out = out
                                    .into_iter()
                                    .map(|who| {
                                        let model = db.get(&who).and_then(|t| t.model);
                                        (who, model)
                                    })
                                    .collect();
                                put_out(
                                    &mut scene.people,
                                    &scene.riders,
                                    &scene.vehicles[i],
                                    physics,
                                    i,
                                    out,
                                    player.character.position,
                                );
                            }
                        }
                    }
                }
                let id = player
                    .driving
                    .and_then(|i| scene.vehicles.get(i))
                    .and_then(|v| v.id.map(|id| (id, v)));
                self.throttle = 0.0;
                self.camera_drive = Default::default();
                let was_honking = std::mem::take(&mut self.honking);
                // In a gunner's or passenger's seat (any but the driver's
                // armed seat 0) nobody drives: its inputs are cleared, as
                // the 360's are when its driver leaves
                // ([`driverless_controls`]).
                let gunner = self.combat.seat > 0;
                if let Some((id, _)) = id
                    && gunner
                {
                    physics.set_driver(id, None);
                    physics.drive(id, driverless_controls());
                    physics.strafe(id, 0.0);
                    physics.fly(id, 0.0);
                } else if let Some((id, v)) = id
                    && !v.wrecked
                {
                    // A car an AI drove gets its own handling back once the
                    // player has its wheel (0x8218A6F0).
                    if physics.set_driver(id, Some(m2_engine::Driver::Player)) {
                        eprintln!("ai handling: {id:?} back on its own handling");
                    }
                    // What her controls ask of it, as the 360's pad
                    // handlers map them ([`crate::drive_controls`]).
                    let flight = v.spec.tuning.flight.filter(|_| v.spec.is_helicopter());
                    let heli = flight.zip(physics.vehicle_transform(id));
                    let crate::drive_controls::Asked {
                        ahead,
                        across,
                        steer,
                        throttle,
                        camera_drive,
                    } = crate::drive_controls::asked(
                        &intent,
                        heli,
                        crate::drive_controls::Kind::of(&v.spec),
                        player.yaw,
                        dt,
                    );
                    self.throttle = throttle;
                    self.camera_drive = camera_drive;
                    if flight.is_some() {
                        physics.strafe(id, across);
                        // Her winch's one button (0x824307C0), the
                        // secondary weapon's switch: `[Tutorial.Winch]`,
                        // "[sswitch] Deploy/Retract winch".
                        if intent.trigger.next_explosive
                            && let Some(state) = self.winches.press(physics, id)
                        {
                            eprintln!("winch: she presses it: {}", state.name());
                        }
                    }
                    // The horn, as long as it is held; each press counts.
                    self.honking = intent.honk;
                    if self.honking && !was_honking {
                        self.honks += 1;
                    }
                    self.steer = steer;
                    physics.drive(
                        id,
                        VehicleControls {
                            throttle: ahead,
                            // Wheels turned the positive way steer left.
                            steer,
                            brake: intent.hold_jump,
                            foot_brake: 0.0,
                            parked: false,
                        },
                    );
                    physics.fly(
                        id,
                        f32::from(u8::from(intent.hold_jump))
                            - f32::from(u8::from(intent.reload_held)),
                    );
                    if intent.right_vehicle {
                        physics.right_vehicle(id);
                    }
                }
                crate::spans::time("physics: step", || physics.step_frame(dt));
                for (part, took) in physics.take_step_parts() {
                    crate::spans::add(part, took);
                }
                if id.is_none() || gunner {
                    self.bikes.leave();
                }
                match id.and_then(|(id, v)| Some((physics.vehicle_transform(id)?, v, id))) {
                    Some((at, v, id)) => {
                        let speed = physics.vehicle_speed(id);
                        if !gunner {
                            let asked = (self.steer, intent.steer_stick, self.throttle);
                            self.bikes.watch(physics, id, &v.spec, asked, dt);
                        }
                        if let Some(i) = player.driving {
                            self.halts.watch(
                                physics,
                                (id, i),
                                &scene.vehicles,
                                speed,
                                self.throttle,
                                dt,
                            );
                        }
                        // In a seat with a turret camera (a gunner's, the
                        // M113 AA driver's) the view turns as the gun's
                        // camera does: no drift back behind the vehicle,
                        // held to its limits about its turret node's rest
                        // frame on the vehicle (0x824C9198, 0x824C95F0;
                        // [`crate::ride::seat_camera_base`]).
                        let seat = self
                            .ride
                            .filter(|r| Some(r.0) == player.driving)
                            .map(|r| r.1);
                        let camera = player.driving.and_then(|_| {
                            crate::ride::seat_camera(crate::ride::Ride::of(v), seat).map(|c| {
                                (
                                    m2_engine::pad_camera::TurretLookTuning::from(&c),
                                    crate::ride::seat_camera_base(&v.spec, &c, at),
                                )
                            })
                        });
                        let mut rig = ChaseRig::of(&v.spec);
                        if let Some((t, (_, base_pitch))) = camera {
                            let (low, high) = t.pitch_up();
                            rig = rig.turret_seat(&v.spec, (low + base_pitch, high + base_pitch));
                        }
                        let velocity = physics.vehicle_velocity(id);
                        let tank = crate::player::ChaseDrive::of(&intent, self.camera_drive);
                        player.chase(at, rig, intent.look, velocity, tank, dt);
                        if let Some((t, (base_yaw, _))) = camera {
                            player.yaw =
                                m2_engine::pad_camera::turret_clamp(player.yaw, base_yaw, t.yaw).0;
                        }
                        // A car's drive counts its wheels; tanks, boats
                        // and helicopters have none (0x824BDD50).
                        let car = !v.spec.tracked
                            && v.spec.kind != m2_engine::vehicle::BOAT
                            && v.spec.kind != m2_engine::vehicle::HELICOPTER;
                        let wheels = car.then_some(v.spec.wheels.len());
                        let follow_her = m2_engine::camera_clear::follows_rider(wheels);
                        player.keep_chase_clear(physics, id, v.spec.bounds, follow_her, dt);
                    }
                    None => {
                        self.halts.clear();
                        player.driving = None;
                        player.chase_target = None;
                        // At an emplaced gun she stands behind it and only
                        // looks.
                        let intent = match self.combat.manned {
                            Some(_) => Intent {
                                movement: Vec2::ZERO,
                                sprint: false,
                                jump: false,
                                ..intent
                            },
                            None => intent,
                        };
                        let waiting = !player.landed;
                        // Seated on it by its seat's clip, she only looks;
                        // its turret turns after the view, at its own pace
                        // ([`crate::combat::MannedTurret`]).
                        // Its turret camera's limits about the way it faces
                        // ([`m2_engine::pad_camera::turret_clamp`]).
                        let turret = self.combat.manned.as_ref().and_then(|m| {
                            Some((
                                m.facing,
                                *world.index.template_db.turret_cameras.get(&m.template)?,
                            ))
                        });
                        player.look_limits = turret.map(|(_, t)| {
                            let (low, high) = t.pitch_up();
                            [low, high]
                        });
                        if self.combat.manned.is_some() && player.seated {
                            player.look(physics, intent, dt);
                            if let Some((facing, t)) = turret {
                                player.yaw =
                                    m2_engine::pad_camera::turret_clamp(player.yaw, facing, t.yaw)
                                        .0;
                            }
                        } else {
                            player.update(physics, intent, dt);
                        }
                        // A fall that hurt her shakes her pad: for 0.15 s
                        // light, 0.5 s heavy, 1 s deadly (0x82205F20 sends
                        // it to the rumble queue before the damage).
                        if let Some(fell) = &player.fell {
                            self.rumble.push(match fell.impact {
                                Some(m2_engine::on_foot::FallImpact::Light) => FALL_RUMBLE[0],
                                Some(m2_engine::on_foot::FallImpact::Heavy) => FALL_RUMBLE[1],
                                None => FALL_RUMBLE[2],
                            });
                        }
                        // Laid on what her crosshair is on, from the gun's
                        // pivot, as a vehicle's turret is laid on it
                        // (`aim_toward` with `Combat::aim_point`), not along
                        // her camera's line: the M101A1's seat camera looks
                        // down 0.5-0.85 rad, and turned with it the barrel
                        // sat at its -10 degree limit while its shot asked
                        // for +0.5..+0.9 (PmcCon033, the 11-27 diagnostic
                        // run of #809: its 4 m barrel into the sandbags).
                        let goal = self
                            .combat
                            .manned
                            .as_ref()
                            .filter(|m| m.turret.is_some())
                            .map(|_| Combat::aim_point(physics, &scene.people, player, None));
                        if let Some(m) = &mut self.combat.manned
                            && let Some(t) = &mut m.turret
                        {
                            let want = goal
                                .map(|g| (g - m.pivot).normalize_or(player.camera_forward()))
                                .unwrap_or_else(|| player.camera_forward());
                            let nodes = t.step(want, m.facing, dt);
                            scene.props.set_turned(m.entity, Some(nodes));
                        }
                        if waiting && player.landed && std::mem::take(&mut player.floor_landed) {
                            log_floor(&scene.props, physics, player.character.position);
                        }
                    }
                }
                // A turret turns after the camera, at its own pace, and
                // its gun tilts to what the crosshair is on: the turret
                // her seat aims (its `ControllerTurret`; see
                // [`m2_engine::vehicle::Aimer`]), the main one only from
                // the seat that names it (the driver's, without seat data).
                let her_seat = player
                    .driving
                    .and_then(|i| self.ride.filter(|r| r.0 == i).map(|r| r.1));
                // A `bIsRiderVulnerable` seat keeps her body in the world
                // (0x822A0958 leaves it on), where blasts find her; and a
                // seated player is hurt at all only in a
                // `bIsPlayerVulnerable` one (0x822889F8).
                player.seat_exposed = player
                    .driving
                    .and_then(|i| scene.vehicles.get(i))
                    .filter(|v| {
                        her_seat_of(v, her_seat)
                            .is_some_and(|s| s.flags.rider_vulnerable && s.flags.player_vulnerable)
                    })
                    .and_then(|v| {
                        let seat = her_seat.or_else(|| {
                            let s = v.spec.seating.as_deref()?;
                            s.seats.get(s.driver()?).map(|t| t.name)
                        });
                        seat_place(physics, v, seat)
                    })
                    .map(|(at, _)| at);
                if let Some(i) = player.driving
                    && let Some(v) = scene.vehicles.get_mut(i)
                    && !v.wrecked
                    && let Some(at) = v.id.and_then(|id| physics.vehicle_transform(id))
                    && let Some(k) = her_seat.and_then(|s| v.spec.aimer_of_seat(s))
                {
                    let goal = Combat::aim_point(physics, &scene.people, player, v.id);
                    v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
                    let m = self.combat.turret_motion.entry(i).or_default();
                    m.aim_rates.resize(v.spec.aimers.len(), 0.0);
                    v.spec
                        .lay_aimer(k, &mut v.aims, &mut m.aim_rates, at, v.turret, goal, dt);
                }
                let aimed = player.driving.and_then(|i| {
                    let v = scene.vehicles.get(i).filter(|v| !v.wrecked)?;
                    Some((i, her_seat.and_then(|s| v.spec.aimer_of_seat(s))?))
                });
                release_turrets(
                    &mut scene.vehicles,
                    &mut self.combat.turret_motion,
                    &mut self.aimed,
                    aimed,
                    dt,
                );
                if let Some(i) = player.driving
                    && let Some(v) = scene.vehicles.get_mut(i)
                    && !v.wrecked
                    && v.spec.turns_main_turret(her_seat)
                    && let Some(at) = v.id.and_then(|id| physics.vehicle_transform(id))
                {
                    let goal = Combat::aim_point(physics, &scene.people, player, v.id);
                    // Turned on from where it was last asked to (on its own
                    // body it lags that, [`m2_engine::Physics::turret_target`]).
                    let motion = self.combat.turret_motion.entry(i).or_default();
                    let target = (motion.yaw_wanted.take())
                        .or_else(|| v.id.and_then(|id| physics.turret_target(id)))
                        .unwrap_or(v.turret);
                    let now = v.id.and_then(|id| physics.turret_yaw(id)).unwrap_or(target);
                    let rate = v.spec.tuning.turret.map_or(TURRET_RATE, |t| t.yaw_speed);
                    let clear = |a: Vec3, b: Vec3| {
                        let (a, b) = (at.transform_point3(a), at.transform_point3(b));
                        let d = b - a;
                        physics.cast_ray_fixed(a, d, d.length()).is_none()
                    };
                    let (wanted, asked) =
                        (v.spec).turn_main_turret(at, goal, now, target, v.gun, rate * dt, &clear);
                    if asked != wanted {
                        motion.yaw_wanted = Some(wanted);
                    }
                    v.turret = asked;
                    if let Some(id) = v.id {
                        physics.turn_turret(id, asked);
                        v.turret = physics.turret_yaw(id).unwrap_or(asked);
                    }
                    if let Some(pivot) = v.spec.gun_pivot {
                        let goal = Combat::aim_point(physics, &scene.people, player, v.id);
                        // The crosshair's point as seen from the gun with
                        // the turret straight ahead.
                        let local = (at * v.spec.turret_transform(v.turret))
                            .inverse()
                            .transform_point3(goal)
                            - pivot;
                        let (down, up) = v.spec.elevation;
                        let want = local.y.atan2(local.with_y(0.0).length()).clamp(down, up);
                        // Asked on from where it was last asked to, by the
                        // 360's pitch spring (0x822749E8, no speed cap); a
                        // gun on its own body is drawn where it has got to
                        // ([`m2_engine::Physics::gun_pitch`]).
                        let from = v.id.and_then(|id| physics.gun_target(id)).unwrap_or(v.gun);
                        // Hers: close to the muzzle the wanted pitch is
                        // only part asked (0x822749E8). The muzzle is
                        // the barrel's length on along the gun as laid
                        // (inferred: pivot to muzzle marker, when the
                        // marker tilts with the gun; else at the pivot).
                        let barrel = v
                            .spec
                            .muzzle
                            .filter(|_| v.spec.muzzle_on_gun)
                            .map_or(0.0, |m| (m - pivot).length());
                        let laid = Vec3::new(0.0, from.sin(), from.cos());
                        let ahead = (local - laid * barrel).dot(laid);
                        let want = m2_engine::vehicle::close_aim(want, from, ahead);
                        let rate = &mut self.combat.turret_motion.entry(i).or_default().gun_rate;
                        v.gun =
                            m2_engine::vehicle::pitch_spring(from, rate, want, dt).clamp(down, up);
                        if let Some(id) = v.id {
                            physics.aim_gun(id, v.gun);
                            v.gun = physics.gun_pitch(id).unwrap_or(v.gun);
                        }
                    }
                    // What is coupled to it (an M2A3's launcher) follows.
                    if let Some(name) = v.spec.main_turret_name() {
                        let goal = Combat::aim_point(physics, &scene.people, player, v.id);
                        let m = self.combat.turret_motion.entry(i).or_default();
                        v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
                        m.aim_rates.resize(v.spec.aimers.len(), 0.0);
                        v.spec.follow_turret(
                            name,
                            &mut v.aims,
                            &mut m.aim_rates,
                            at,
                            v.turret,
                            goal,
                            dt,
                        );
                    }
                }
            } else {
                self.halts.clear();
                crate::spans::time("physics: step", || physics.step_frame(dt));
                for (part, took) in physics.take_step_parts() {
                    crate::spans::add(part, took);
                }
            }
        }
        split("game: player and physics");
        self.log_first_steps(dt);
        // Loose pieces gone out of the world went with it: the props all of
        // whose pieces went are taken away too.
        if let Some(world) = self.scene.world.as_mut() {
            let gone = world.physics.take_out_of_world();
            if !gone.is_empty() {
                self.scene.props.out_of_world(&mut world.physics, &gone);
            }
        }
        self.look_up_beds();
        // The helicopters with a `Winch` get theirs, hung from their
        // `WinchBone` hardpoint; then each winch's update for the frame's
        // steps.
        if let (Some(source), Some(world)) = (self.scene.source.as_mut(), self.scene.world.as_mut())
        {
            for v in &self.scene.vehicles {
                let Some(id) = v.id else { continue };
                if !self.winches.unseen(id) {
                    continue;
                }
                let Some(p) = world
                    .index
                    .template_db
                    .winch_for(&v.spec.label, v.spec.model)
                else {
                    continue;
                };
                // The hardpoint `WinchBone` names, a node of its model; with
                // none so named, its origin (0x82198568: 0x8241E478 finding
                // nothing leaves the point at 0, 0, 0).
                let found = p.bone.and_then(|bone| {
                    crate::hijack::nodes(source, v.spec.model)
                        .into_iter()
                        .find(|(n, _)| *n == bone)
                        .map(|(_, at)| at)
                });
                eprintln!(
                    "winch: {} has one, {} m of cable at {}",
                    v.spec.label,
                    p.length,
                    found.map_or("its origin (no WinchBone node)".to_owned(), |at| format!(
                        "{at:.2?}"
                    ))
                );
                self.winches.add(id, p, found.unwrap_or(Vec3::ZERO));
            }
            // A delivery's helicopter flown by its AI pilot has its template's
            // winch too, paid out: the delivery scripts put it out
            // (`Object.SetWinchState` `deployed`) and hang the cargo on it
            // (`Object.AttachCargoToWinch`) before `Ai.Deliver` (from the
            // scripts: the support and contract deliveries' modules).
            for (id, model, label) in self.scene.flights.winch_bodies() {
                if !self.winches.unseen(id) {
                    continue;
                }
                let Some(p) = world.index.template_db.winch_for(&label, model) else {
                    continue;
                };
                let found = p.bone.and_then(|bone| {
                    crate::hijack::nodes(source, model)
                        .into_iter()
                        .find(|(n, _)| *n == bone)
                        .map(|(_, at)| at)
                });
                eprintln!(
                    "winch: the delivery's {label} has one, {} m of cable; deployed",
                    p.length
                );
                self.winches.add(id, p, found.unwrap_or(Vec3::ZERO));
                self.winches
                    .set_state(id, m2_engine::winch::WinchState::Deployed);
            }
        }
        // What a magnet might take, gathered only while one could: each
        // vehicle with its `ConnectPoint`s' nodes.
        split("vehicles: first steps, beds, stream");
        let cargo = if self.winches.magnet_ready() {
            let mut near = self.winch_cargo();
            near.extend(self.winch_props());
            near
        } else {
            Vec::new()
        };
        if let Some(world) = self.scene.world.as_mut() {
            let physics = &mut world.physics;
            self.winches
                .retain(|id| physics.vehicle_transform(id).is_some());
            for (carrier, taken) in self.winches.step(physics, dt, &cargo) {
                match taken {
                    crate::winches::Load::Prop(g, _) => {
                        eprintln!("winch: {carrier:?}'s magnet took the prop {g:#x}");
                    }
                    crate::winches::Load::Vehicle(id) => {
                        eprintln!("winch: {carrier:?}'s magnet took {id:?}");
                    }
                }
            }
        }
        // What her own helicopter's winch let go of (here or by the
        // scripts) lands hard once; a delivery's does not.
        let hers = (self.scene.player.as_ref())
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i)?.id);
        for (by, dropped) in self.winches.take_dropped() {
            if crate::winches::lands_hard(by, hers) {
                eprintln!("winch: let go of {dropped:?}; its next crash is x120");
                self.combat.mark_dropped(dropped);
            } else {
                eprintln!("winch: {by:?} let go of {dropped:?}");
            }
        }
        self.hang_deliveries_on_cables();
        // Each one's own collision goes on it for the goods on its bed.
        if let Some(world) = &mut self.scene.world {
            for v in &self.scene.vehicles {
                if let (Some(id), Some(Some(shape))) = (v.id, self.bed_shapes.get(&v.spec.model)) {
                    world.physics.add_bed(id, shape);
                }
            }
        }
        let beds: Vec<Option<Vec3>> = self
            .scene
            .vehicles
            .iter()
            .map(|v| self.beds.get(&v.spec.model).copied().flatten())
            .collect();
        let focus = self.focus();
        // Vehicles under the water long enough sink.
        self.sink(dt);
        // People walking and helicopters' rotors push plants: trees and
        // bushes with wind parts show their swaying set while pushed.
        self.blow_foliage(dt);
        // The bones a raised alarm tower's script set turning.
        self.scene.props.step_switched(dt);
        split("vehicles: winches, cargo, sink, foliage");
        if let Some(world) = &mut self.scene.world {
            let driven = self
                .scene
                .player
                .as_ref()
                .filter(|_| self.on_foot)
                .and_then(|p| p.driving);
            // Before any AI drives one she has got out of.
            tell_aboard(&mut world.physics, &self.scene.vehicles, driven);
            let hold = world.settings.detail_radius;
            // Those that may turn out to have nobody driving them.
            let mut idle = Vec::new();
            for (i, v) in self.scene.vehicles.iter_mut().enumerate() {
                let Some(id) = v.id else { continue };
                // A gunship flies by its pilot ([`crate::gunships`]): not
                // held, parked or still.
                if (v.guid.or(v.spot.map(|s| s.0))).is_some_and(|e| self.gunships.owns(e)) {
                    if let Some(spin) = world.physics.rotor_speed(id) {
                        v.rolled = m2_engine::vehicle::rotor_angle(v.rolled, spin, dt);
                    }
                    continue;
                }
                // A pursuit's car is driven at her ([`crate::pursuers`]):
                // not held or parked.
                if v.spot.is_some_and(|(e, _, _)| self.pursuers.owns(e)) {
                    v.rolled += world.physics.vehicle_rolling(id) * dt;
                    continue;
                }
                // Far from her, the island's ground streams out from under
                // a vehicle: it is held where it stands until she comes
                // back and the ground under it is in again.
                if driven != Some(i) {
                    hold_far(&mut world.physics, &self.traffic, v, id, focus, hold);
                }
                if v.spec.is_helicopter() {
                    // Every helicopter's rotors turn by its rotor's speed,
                    // flown or not: a parked one's winds down as its
                    // rotor does ([`m2_engine::vehicle::rotor_angle`]).
                    if let Some(spin) = world.physics.rotor_speed(id) {
                        v.rolled = m2_engine::vehicle::rotor_angle(v.rolled, spin, dt);
                    }
                } else {
                    // As the chassis moves forward: a parked or held
                    // vehicle's tracks stand still (playtest 5).
                    v.rolled += world.physics.vehicle_rolling(id) * dt;
                    // Its fake wheels (a trailer's) feel for the ground.
                    step_fake_wheels(world, v, id, dt);
                }
                // Nobody at the wheel: its inputs are cleared, as the
                // 360's are when its driver leaves ([`driverless_controls`]):
                // it rolls on, slowed by its tyres, and a helicopter's lift
                // is let go. Any other's wait until the AI drivers below have
                // had their turn ([`settle_undriven`]).
                if driven != Some(i) {
                    if v.spec.is_helicopter() {
                        world.physics.set_driver(id, None);
                        world.physics.drive(id, driverless_controls());
                        world.physics.fly(id, 0.0);
                    } else {
                        idle.push(id);
                    }
                }
            }
            // The armies' patrols with a foe leave their paths for it.
            split("vehicles: each one's hold and detail");
            let mut foes: Vec<_> = self
                .combat
                .crew_foes(driven.is_some())
                .into_iter()
                .filter(|f| {
                    self.scene
                        .vehicles
                        .get(f.0)
                        .is_some_and(|v| self.traffic.patrols(v))
                })
                .collect();
            // And those whose driver the scripts ordered at something
            // ([`crate::orders`]), before a foe if the order outranks it.
            for (i, v) in self.scene.vehicles.iter().enumerate() {
                let of = v.guid.or(v.spot.map(|s| s.0));
                let told = of.and_then(|g| self.combat.ordered.get(&g));
                let Some(t) = told.and_then(|o| o.iter().find(|t| t.driver)) else {
                    continue;
                };
                if driven == Some(i) || (foes.iter().any(|f| f.0 == i) && !t.outranks_a_foe()) {
                    continue;
                }
                foes.retain(|f| f.0 != i);
                foes.push((i, t.at, false));
            }
            let template_db = &world.index.template_db;
            if let Some(install) = &self.scene.install
                && self.path_hints.load(install, template_db)
            {
                let placed = world
                    .index
                    .objects
                    .iter()
                    .filter(|o| self.path_hints.has(o.template))
                    .count();
                eprintln!("path hints: {placed} placed objects offer them");
            }
            let (objects, props, path_hints) =
                (&world.index.objects, &self.scene.props, &self.path_hints);
            let hints = |key: StaticKey| {
                path_hints.of(key, |k| match k {
                    StaticKey::Object(i) => {
                        objects.get(i).map(|o| (o.template, o.position, o.rotation))
                    }
                    StaticKey::Entity(e) => props
                        .get(e)
                        .map(|(p, _)| (p.template, p.position, p.rotation)),
                    _ => None,
                })
            };
            self.assaults.people =
                query_people(&self.scene.people, &self.scene.riders, &self.scene.vehicles);
            crate::spans::time("vehicles: armies drive", || {
                self.assaults.drive(
                    &mut world.physics,
                    &mut self.scene.vehicles,
                    &foes,
                    |v| template_db.vehicle_labels_for(&v.spec.label, v.spec.model),
                    &hints,
                    dt,
                );
            });
            crate::spans::time("vehicles: traffic drive", || {
                self.traffic.drive(
                    &mut world.physics,
                    &self.scene.vehicles,
                    driven,
                    &self.assaults,
                    dt,
                );
            });
            // Out of the world: a vehicle whose height goes past ±2,048 m
            // is taken away, unless she drives it (`Removal_CheckHeight`
            // 0x822569C0, [`m2_engine::seats::out_of_world`]).
            split("vehicles: foes, armies and traffic");
            for (i, v) in self.scene.vehicles.iter_mut().enumerate() {
                let Some(id) = v.id else { continue };
                let y = world.physics.vehicle_transform(id).map(|m| m.w_axis.y);
                if driven != Some(i) && y.is_some_and(m2_engine::seats::out_of_world) {
                    eprintln!(
                        "removal: the {} went out of the world at y {:.0}",
                        v.spec.label,
                        y.unwrap_or(0.0)
                    );
                    v.id = None;
                    world.physics.remove_vehicle(id);
                }
            }
            // A pursuit's gunships, at her.
            if let Some(p) = self.scene.player.as_ref() {
                let her = p.character.position;
                let her_velocity = match p.driving.and_then(|i| self.scene.vehicles.get(i)?.id) {
                    Some(id) => world.physics.vehicle_velocity(id),
                    None => p.character.velocity,
                };
                // One she took is hers to fly.
                let taken = p.driving.and_then(|i| self.scene.vehicles.get(i));
                if let Some(g) = taken.and_then(|v| v.guid.or(v.spot.map(|s| s.0))) {
                    self.gunships.leave(g);
                }
                let mut seed = self.gunships.random();
                let hers = p.driving.and_then(|i| self.scene.vehicles.get(i)?.id);
                self.gunships.disguised_as = self.scene.people.disguised_as;
                self.gunships.fly(
                    &mut world.physics,
                    &mut self.scene.vehicles,
                    her,
                    her_velocity,
                    hers,
                    || {
                        seed = (seed * 7919.17).fract();
                        seed
                    },
                    dt,
                );
                // And its cars.
                let in_vehicle = p.driving.is_some();
                let hers = p.driving.and_then(|i| self.scene.vehicles.get(i));
                let she = crate::pursuers::Her {
                    forward: hers
                        .and_then(|v| world.physics.vehicle_transform(v.id?))
                        .map_or(Vec3::new(p.yaw.sin(), 0.0, p.yaw.cos()), |t| {
                            t.transform_vector3(Vec3::Z).normalize_or(Vec3::Z)
                        }),
                    size: hers.map_or(0.0, |v| {
                        let (lo, hi) = v.spec.bounds;
                        (hi.x - lo.x).max(hi.z - lo.z)
                    }),
                    vehicle: hers.and_then(|v| v.id),
                    swimming: p.swimming(),
                };
                self.pursuers.people =
                    query_people(&self.scene.people, &self.scene.riders, &self.scene.vehicles);
                self.pursuers.disguised_as = self.scene.people.disguised_as;
                self.pursuers.drive(
                    &mut world.physics,
                    &mut self.scene.vehicles,
                    her,
                    her_velocity,
                    in_vehicle,
                    she,
                    |v| {
                        world
                            .index
                            .template_db
                            .vehicle_labels_for(&v.spec.label, v.spec.model)
                    },
                    &hints,
                    dt,
                );
                self.combat.pilot_shots = self.gunships.shots.clone();
                self.combat
                    .pilot_shots
                    .extend(self.pursuers.shots.iter().copied());
                self.combat.pilot_view = Some((self.camera.position, self.camera.forward()));
                // Soldiers' pauses are doubled while out of her view
                // (0x822F0098).
                self.scene.people.camera = self.combat.pilot_view;
            }
            split("vehicles: pursuits and gunships");
            self.paths
                .drive(&mut world.physics, &self.scene.vehicles, driven, &hints, dt);
            let walking = self
                .scene
                .player
                .as_ref()
                .filter(|p| p.driving.is_none())
                .map(|p| p.character.position);
            self.roads.drive(
                &mut world.physics,
                &self.scene.vehicles,
                &world.index.roads,
                driven,
                walking,
                dt,
            );
            hold_hijack_steer(
                &mut world.physics,
                &self.scene.vehicles,
                driven,
                self.hijack_steer,
            );
            settle_undriven(&mut world.physics, &mut self.traffic, &idle);
            split("vehicles: paths and roads");
            crate::spans::time("knocks: pickups run over", || {
                run_over_pickups(world, &mut self.scene.flights, &self.scene.vehicles);
            });
            // Where she is, for the goods' hibernation (`knock_loose`).
            let hero = self
                .scene
                .player
                .as_ref()
                .map_or(self.camera.position, |p| p.character.position);
            let (knocked, met_loose) = knock_loose(
                world,
                &mut self.scene.props,
                &self.scene.vehicles,
                (&beds, &mut self.beds_told),
                &mut self.destruction,
                self.scene.install.as_ref(),
                hero,
            );
            let bumped = std::time::Instant::now();
            let bumps = world.physics.take_person_bumps();
            if !bumps.is_empty() {
                let her = self.scene.player.as_ref().map(|p| p.character.position);
                let hero = self.scene.hero.template().to_owned();
                person_bumps(
                    world,
                    &mut self.scene.props,
                    &mut self.scene.people,
                    her.map(|at| (hero.as_str(), at)),
                    &mut self.destruction,
                    self.scene.install.as_ref(),
                    &mut self.combat,
                    bumps,
                );
            }
            crate::spans::add("knocks: people bumped", bumped.elapsed());
            // Log only: for a while after goods are loaded, each frame,
            // whether their vehicle and they sleep (what wakes a load).
            split("vehicles: pickups, knocks, bumps");
            let loaded = self.scene.props.cargo_count();
            if loaded != self.cargo_watch.0 {
                self.cargo_watch = (loaded, CARGO_WAKE_LOG);
            }
            if self.cargo_watch.1 > 0 {
                self.cargo_watch.1 -= 1;
                for (i, v) in self.scene.vehicles.iter().enumerate() {
                    let Some(id) = v.id.filter(|_| self.scene.props.carrying(i)) else {
                        continue;
                    };
                    let awake: Vec<String> = self
                        .scene
                        .props
                        .cargo_states(&world.physics, i, id)
                        .into_iter()
                        .filter(|c| c.2 == Some(false))
                        .map(|(e, d, _)| format!("{e:#x} {:.3}", d.length()))
                        .collect();
                    eprintln!(
                        "cargo-wake: frame {} after the last load: the {} {}, {} of its goods awake [{}]",
                        CARGO_WAKE_LOG - self.cargo_watch.1,
                        v.spec.label,
                        if world.physics.vehicle_asleep(id) {
                            "asleep"
                        } else {
                            "awake"
                        },
                        awake.len(),
                        awake.join("; ")
                    );
                }
            }
            // Its vertical velocity a moment after each knock, against
            // just before (a kick up shows here).
            self.kicks.extend(
                knocked
                    .into_iter()
                    .map(|(id, label, vy)| (id, label, vy, KICK_LOOK)),
            );
            let physics = &world.physics;
            self.kicks.retain_mut(|(id, label, vy, left)| {
                *left -= dt;
                if *left > 0.0 {
                    return true;
                }
                eprintln!(
                    "knocked loose: the {label} going up {vy:.2} m/s before, {:.2} m/s {KICK_LOOK} s after",
                    physics.vehicle_velocity(*id).y
                );
                false
            });
            // What rides loose on a vehicle goes where its body went; what
            // slid or tipped off the bed is noted.
            let vehicles = &self.scene.vehicles;
            let physics = &world.physics;
            let aboard = |index: usize, centre: Vec3| {
                let Some(v) = vehicles.get(index) else {
                    return false;
                };
                let (Some(id), Some(bed)) = (v.id, beds.get(index).copied().flatten()) else {
                    return true;
                };
                physics
                    .vehicle_transform(id)
                    .is_none_or(|place| within_bed(place, v.model.bounds, bed, centre))
            };
            // Log only: where the bed test put each load as she gets into or
            // out of a vehicle carrying it, and for a few frames after
            // (OilCon020: a crate "came off" as she sat in the El Grande).
            let driving = self.scene.player.as_ref().and_then(|p| p.driving);
            if driving != self.cargo_seat.0 {
                self.cargo_seat = (driving, CARGO_SEAT_LOG);
            }
            if self.cargo_seat.1 > 0 {
                let frame = CARGO_SEAT_LOG - self.cargo_seat.1;
                self.cargo_seat.1 -= 1;
                for (e, index, centre, on) in self.scene.props.cargo_riding_now(physics) {
                    if !on {
                        continue;
                    }
                    let v = &vehicles[index];
                    eprintln!(
                        "cargo-seat: frame {frame} after she {} (driving {driving:?}): {e:#x} on vehicle {index} ({}, body {:?}): {}",
                        if driving.is_some() { "sat in" } else { "left" },
                        v.spec.label,
                        v.id,
                        bed_test_report(
                            v.id.and_then(|id| physics.vehicle_transform(id)),
                            v.model.bounds,
                            beds.get(index).copied().flatten(),
                            centre
                        )
                    );
                }
            }
            // For checks: how many goods are still aboard the vehicle she
            // drives at each mark of the way (250 m, 500 m, ...).
            let riding = self.scene.props.cargo_riding_now(physics);
            let place = driving
                .and_then(|i| vehicles.get(i)?.id)
                .and_then(|id| physics.vehicle_transform(id))
                .map(|m| m.w_axis.truncate());
            let (next, lines) = cargo_drive_marks(self.cargo_drive, driving, place, &riding, |i| {
                vehicles[i].spec.label.clone()
            });
            self.cargo_drive = next;
            for line in lines {
                eprintln!("{line}");
            }
            for (e, index, at) in self.scene.props.carry(physics, aboard) {
                let v = &vehicles[index];
                let speed = v.id.map_or(0.0, |id| physics.vehicle_speed(id));
                eprintln!(
                    "cargo: {e:#x} comes off the {} at {at:.1}, it going {speed:.1} m/s",
                    v.spec.label
                );
                eprintln!(
                    "cargo-off: {e:#x} vehicle {index} ({}, body {:?}), she driving {driving:?}: {}",
                    v.spec.label,
                    v.id,
                    bed_test_report(
                        v.id.and_then(|id| physics.vehicle_transform(id)),
                        v.model.bounds,
                        beds.get(index).copied().flatten(),
                        at
                    )
                );
            }
            // A crash throws her off the seat she rides, no exit pressed
            // (0x8218A138's rider loop: its velocity changed by more than
            // her seat's `TossSpeedChange` in one update; Xenia: a Chopper
            // stopping from 19.4 m/s, |dv| 18.34 then 21.08 m/s).
            if let Some(player) = &mut self.scene.player
                && let Some(i) = player.driving
                && let Some(v) = self.scene.vehicles.get(i)
            {
                let seat = self.ride.filter(|r| r.0 == i).map(|r| r.1);
                let jolt = v.id.map_or(0.0, |id| world.physics.vehicle_jolt(id));
                if her_seat_of(v, seat).is_some_and(|s| s.tosses_at(jolt)) {
                    eprintln!(
                        "toss: the {} lurches {jolt:.1} m/s in an update: she is thrown off",
                        v.spec.label
                    );
                    get_out(&world.physics, v, seat, player);
                    self.ride = None;
                }
            }
            // Vehicles running into each other hurt each other and the
            // parts where they met.
            split("vehicles: cargo carried");
            self.combat.driven = self.scene.player.as_ref().and_then(|p| p.driving);
            if let Some(v) = (self.combat.driven).and_then(|i| self.scene.vehicles.get(i))
                && let Some(line) =
                    first_seat_line(&mut self.seats_logged, &world.index.template_db, &v.spec)
            {
                eprintln!("{line}");
            }
            let crashes = crate::spans::time("vehicles: crashes", || {
                self.combat
                    .vehicle_crashes(&mut world.physics, &mut self.scene.vehicles)
            });
            for (struck, other, closing, damage, _) in crashes {
                let v = &self.scene.vehicles[struck];
                eprintln!(
                    "crash: the {} hit by the {} at {closing:.1} m/s takes {damage:.1} ({:.0} of {:.0} left)",
                    v.spec.label,
                    self.scene.vehicles[other].spec.label,
                    (v.most_health() - v.damage).max(0.0),
                    v.most_health()
                );
            }
            // Vehicles running into the world (the ground, rocks, walls,
            // buildings) are hurt as by another vehicle, by the damage
            // table's cell for what they met.
            let terrain = m2_assets::name_hash(m2_engine::durability::TERRAIN_KEY);
            let crashes = {
                let index = &world.index;
                let props = &self.scene.props;
                let key_of = |k: StaticKey| match k {
                    StaticKey::Cell(_) => Some(terrain),
                    StaticKey::Object(i) | StaticKey::Member(i, _) => index
                        .objects
                        .get(i)
                        .and_then(|o| index.template_db.modifiers.get(&o.template).copied()),
                    StaticKey::Entity(e) => props
                        .get(e)
                        .and_then(|(p, _)| index.template_db.modifiers.get(&p.template).copied()),
                };
                self.combat
                    .met_loose(&self.scene.vehicles, key_of, met_loose);
                self.combat
                    .world_crashes(&mut world.physics, &mut self.scene.vehicles, key_of)
            };
            for (i, key, closing, damage) in crashes {
                let v = &self.scene.vehicles[i];
                eprintln!(
                    "crash: the {} hit {key:?} at {closing:.1} m/s, takes {damage:.1} ({:.0} of {:.0} left)",
                    v.spec.label,
                    (v.most_health() - v.damage).max(0.0),
                    v.most_health()
                );
            }
            // Every new meeting of the two kinds above is heard, damaging or
            // not (0x8235E3A8): the sound table's cue for the two sides'
            // `SoundKey`s, three a frame.
            split("vehicles: crashes and hits");
            let hits = std::mem::take(&mut self.combat.hit_events);
            // The pedestrians read the same hits (queue 0x83175048,
            // 0x823052A0): a round's impact frightens those near it, far
            // from the shooter too.
            for h in &hits {
                self.scene.people.fright(h.at, crate::npc::IMPACT_CHATTER);
            }
            let hero = self.scene.hero.template().to_owned();
            for (at, cue, cell) in hit_cues(
                &world.index,
                &self.scene.props,
                &self.scene.vehicles,
                &self.scene.people,
                &hero,
                hits,
            ) {
                self.combat.contact(at, cue, 1.0, cell, true);
            }
            for b in std::mem::take(&mut self.combat.blows) {
                let key = struck_sound_key(
                    &world.index,
                    &self.scene.props,
                    &self.scene.vehicles,
                    &self.scene.people,
                    &hero,
                    b.struck,
                );
                // The bare ground is no object of the bash's query as far
                // as known: no sound is made up for it.
                if let combat::Struck::Static(Some(StaticKey::Cell(_)) | None, _) = b.struck {
                    eprintln!("bash: the blow met {:?}, no object: not heard", b.struck);
                    continue;
                }
                self.combat.cue_sound(combat::Sound::Blow {
                    at: b.at,
                    set: b.set,
                    key,
                });
            }
            let contacts = std::mem::take(&mut self.combat.contacts);
            for (at, cue, level, vehicle, mass) in contact_cues(
                &world.index,
                &world.physics,
                &self.scene.props,
                &self.scene.vehicles,
                contacts,
            ) {
                self.combat.contact(at, cue, level, mass, false);
                self.combat.vehicle_contacts_heard += u32::from(vehicle);
            }
            // What came down (to a vehicle, the traffic's too, or a blast
            // last tick) comes down whether she is on foot or the free
            // camera flies: its island copy has lost its collision already.
            split("vehicles: hit and contact cues");
            self.destruction.burn(
                world,
                &mut self.scene.props,
                self.scene.install.as_ref(),
                dt,
            );
            self.destruction.update(
                world,
                &mut self.scene.props,
                &mut self.combat,
                self.scene.install.as_ref(),
            );
            split("vehicles: destruction");
            self.scene.props.advance(dt);
            // Those whose collapse ended leave their `CollapseState`, and
            // are heard as what leaving it sends says (the crash after
            // the rumble).
            for e in self.scene.props.take_collapsed() {
                let props = &self.scene.props;
                let Some(at) = props.centre(e) else { continue };
                let template = props.get(e).map_or(0, |(p, _)| p.template);
                let sent = props.state_messages(e, m2_engine::StateFx::COLLAPSE, true);
                eprintln!("collapse: {e:#x} ({template:08x}) is down; leaving sends {sent:08x?}");
                self.combat.collapse_ended(at, template, &sent);
            }
            self.held_fx_wait -= dt;
            if self.held_fx_wait <= 0.0 {
                self.held_fx_wait = HELD_FX_GAP;
                water_effects(
                    world,
                    &self.scene.vehicles,
                    &self.scene.splashes,
                    &mut self.combat,
                );
                exhaust_smoke(
                    world,
                    &self.scene.vehicles,
                    &self.scene.smokes,
                    self.scene.player.as_ref(),
                    &mut self.combat,
                );
            }
        }
        split("game: vehicles");
        // The pursuit's people on foot, pursuit or not as its leash.
        if let Some(p) = self.scene.player.as_ref() {
            let her = p.character.position;
            self.scene.people.prune_waiting(
                self.scene.world.as_mut().map(|w| &mut w.physics),
                |e| self.pursuers.sent_as(e),
                her,
            );
        }
        let threat = self
            .scene
            .player
            .as_ref()
            .and_then(|p| self.combat.target(p, self.on_foot));
        // What she is in, for soldiers to see her by; on foot, her own
        // `Visibility` by how she moves (her hero's `StimulusModifier`).
        // Inferred: still is under 0.1 m/s, fast past her walk, and
        // sneaking is crouched aiming in, the alpha's one crouch.
        let modifier = self.scene.world.as_ref().and_then(|w| {
            w.index
                .template_db
                .stimulus_modifiers
                .get(self.scene.hero.upgrade_template())
                .copied()
        });
        // Her horn, while held, is a world object minds hear and see
        // (0x8242E7A0: made at her vehicle and moved with it).
        self.scene.people.horn = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .filter(|_| self.honking)
            .and_then(|i| self.scene.vehicles.get(i))
            .and_then(|v| v.id)
            .zip(self.scene.world.as_ref())
            .and_then(|(id, w)| w.physics.vehicle_transform(id))
            .map(|m| m.w_axis.truncate());
        // And to hear her by: her own `Audibility` by the same, or her
        // vehicle's.
        let heard = self.scene.world.as_ref().and_then(|w| {
            w.index
                .template_db
                .audibilities
                .get(self.scene.hero.base_template())
                .copied()
        });
        self.scene.people.her_audibility = self
            .scene
            .player
            .as_ref()
            .and_then(|p| match p.driving {
                Some(i) => self
                    .scene
                    .vehicles
                    .get(i)
                    .and_then(|v| v.spec.tuning.audibility),
                None => heard.map(|a| {
                    let speed = p.character.velocity.with_y(0.0).length();
                    let motion = if speed < 0.1 {
                        m2_engine::ai::Motion::Still
                    } else if speed > p.motion.paces[0] + 0.1 {
                        m2_engine::ai::Motion::Fast
                    } else {
                        m2_engine::ai::Motion::Walking
                    };
                    a * modifier.map_or(1.0, |m| m.audibility(motion, p.aiming))
                }),
            })
            .unwrap_or(0.0);
        // Driving faster than 4 m/s sets her driving noise (3 s).
        let driving_fast = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i))
            .and_then(|v| v.id)
            .zip(self.scene.world.as_ref())
            .map(|(id, w)| w.physics.vehicle_velocity(id))
            .is_some_and(|v| v.length() > m2_engine::stimulus::DRIVING_NOISE);
        if driving_fast {
            self.scene
                .people
                .noise
                .set(crate::npc::HER, m2_engine::stimulus::NoiseClass::Driving);
        }
        self.scene.people.her_visibility =
            self.scene.player.as_ref().and_then(|p| match p.driving {
                Some(i) => self
                    .scene
                    .vehicles
                    .get(i)
                    .and_then(|v| v.spec.tuning.visibility),
                None => modifier.map(|m| {
                    let speed = p.character.velocity.with_y(0.0).length();
                    let motion = if speed < 0.1 {
                        m2_engine::ai::Motion::Still
                    } else if speed > p.motion.paces[0] + 0.1 {
                        m2_engine::ai::Motion::Fast
                    } else {
                        m2_engine::ai::Motion::Walking
                    };
                    crate::npc::ON_FOOT_VISIBILITY * m.visibility(motion, p.aiming)
                }),
            });
        // What she is in, for soldiers whose guns are no use against it.
        self.scene.people.target_armour = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i))
            .and_then(|v| v.spec.tuning.armour)
            .unwrap_or(1);
        // The armies' vehicles, for those at war with them. A vehicle's
        // side is its crew's; an empty one is nobody's.
        let driven = self.scene.player.as_ref().and_then(|p| p.driving);
        let physics = self.scene.world.as_ref().map(|w| &w.physics);
        let subjects: Vec<_> = self
            .scene
            .vehicles
            .iter()
            .enumerate()
            .filter(|(i, v)| !v.wrecked && Some(*i) != driven)
            .filter_map(|(_, v)| {
                let faction = v.army()?;
                let at = physics?.vehicle_transform(v.id?)?;
                let drivers = &self.scene.people.vehicle_drivers;
                Some(crate::npc::VehicleSubject {
                    faction,
                    judged_by: v.guid.map(|g| drivers.get(&g).copied().unwrap_or(g)),
                    at: at.transform_point3(Vec3::Y),
                    visibility: v.spec.tuning.visibility.unwrap_or(200.0),
                    armour: v.spec.tuning.armour.unwrap_or(1),
                    threat: vehicle_threat(&v.spec),
                    priority: v
                        .guid
                        .is_some_and(|g| self.scene.people.priority.contains(&g)),
                    vehicle: v.id,
                    hint: vehicle_hint(&v.spec.tuning),
                    speed: v
                        .id
                        .map_or(0.0, |id| physics.map_or(0.0, |p| p.vehicle_speed(id))),
                    row: v.spec.tuning.key,
                })
            })
            .collect();
        self.scene.people.vehicle_subjects = subjects;
        // Her row of the damage table, and the table, for what soldiers'
        // weapons are worth against her and the armies' vehicles.
        self.scene.people.her_row = Some(
            self.scene
                .player
                .as_ref()
                .and_then(|p| p.driving)
                .and_then(|i| self.scene.vehicles.get(i))
                .and_then(|v| v.spec.tuning.key)
                .unwrap_or_else(|| m2_assets::name_hash("Hero")),
        );
        if self.scene.people.damage_table.is_none() {
            self.scene.people.damage_table = self.combat.damage_table.clone();
        }
        // What she carries, for her threat to soldiers: a vehicle's mounts
        // when she drives one, else her guns' own `WeaponHint`s.
        let driven = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i))
            .map(|v| crate::npc::Arms::Vehicle {
                threat: vehicle_threat(&v.spec),
                priority: false,
            });
        // The vehicle she drives, for soldiers to chase.
        self.scene.people.her_driving = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .map(|i| crate::npc::VEHICLES + i as u32);
        self.scene.people.her_body = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i))
            .and_then(|v| v.id);
        self.scene.people.her_arms =
            Some(driven.unwrap_or(crate::npc::Arms::Person(self.combat.carried_hints())));
        if let Some(world) = &mut self.scene.world
            && (!self.on_foot || self.scene.player.as_ref().is_none_or(|p| p.landed))
        {
            // Their path searches meet the hinted objects' `AiHintNode`
            // points, as the vehicles' do.
            let (objects, props, path_hints) =
                (&world.index.objects, &self.scene.props, &self.path_hints);
            let hints = |key: StaticKey| {
                path_hints.of(key, |k| match k {
                    StaticKey::Object(i) => {
                        objects.get(i).map(|o| (o.template, o.position, o.rotation))
                    }
                    StaticKey::Entity(e) => props
                        .get(e)
                        .map(|(p, _)| (p.template, p.position, p.rotation)),
                    _ => None,
                })
            };
            // Where the camera looks, for how well she sees a fleeing
            // civilian ([`m2_engine::civ_panic`]).
            self.scene.people.panic_view = Some((self.camera.position, self.camera.forward()));
            // The vehicles a soldier may take to chase her: upright, not
            // wrecked, nobody aboard, not hers or the pursuit's, placed by
            // the island's layers. The entrance is the driver's side, 1 m
            // out (invented, until the entrance pick is ported).
            let driven = self.scene.player.as_ref().and_then(|p| p.driving);
            self.scene.people.usable_vehicles = self
                .scene
                .vehicles
                .iter()
                .enumerate()
                .filter(|(i, v)| {
                    !v.wrecked
                        && v.crew.is_empty()
                        && Some(*i) != driven
                        && v.spot.is_some_and(|(e, _, _)| !self.pursuers.owns(e))
                })
                .filter_map(|(i, v)| {
                    let m = world.physics.vehicle_transform(v.id?)?;
                    if m.y_axis.truncate().normalize_or_zero().y < 0.75 {
                        return None;
                    }
                    let (lo, hi) = v.spec.bounds;
                    let side = Vec3::new(hi.x + 1.0, 0.0, (lo.z + hi.z) * 0.5);
                    Some(crate::npc::UsableVehicle {
                        index: i,
                        at: m.transform_point3(Vec3::ZERO),
                        entrance: m.transform_point3(side),
                    })
                })
                .collect();
            // The hardpoint and seat spawners' owners: their hardpoints
            // (a shown prop's, else a placed object's model's) and health.
            let wanted = self.scene.people.owners_wanted(&world.index.spawns, focus);
            for (owner, name) in wanted {
                let prop = self
                    .scene
                    .props
                    .hardpoint(owner, name)
                    .map(|((p, q), (at, turn))| Some((at + turn * p, turn * q)));
                let object = world.object_of_entity(owner);
                let placed = prop.or_else(|| {
                    let i = object?;
                    let o = world.index.objects.get(i)?;
                    let model = world.object_model(i)?;
                    Some(
                        m2_engine::model::hardpoint(&model.hardpoints, name).map(|m| {
                            let (_, q, p) = m.to_scale_rotation_translation();
                            (o.position + o.rotation * p, o.rotation * q)
                        }),
                    )
                });
                if let Some(placed) = placed {
                    self.scene.people.hardpoints.insert((owner, name), placed);
                }
                let key = match (self.scene.props.get(owner), object) {
                    (Some(_), _) => Some(StaticKey::Entity(owner)),
                    (None, Some(i)) => Some(StaticKey::Object(i)),
                    _ => None,
                };
                let health =
                    key.and_then(|k| self.destruction.health_of(world, &self.scene.props, k));
                self.scene.people.owners.insert(owner, health);
            }
            let her = self.scene.player.as_mut().filter(|_| self.on_foot);
            self.scene.people.make_solid(
                &mut world.physics,
                her.and_then(|p| solid_hero(p, &self.boarding)),
            );
            self.scene.people.her_gun = self.combat.manned.as_ref().map(|m| m.entity);
            self.scene.people.update_with_hints(
                &mut world.physics,
                &world.index.spawns,
                focus,
                threat,
                &hints,
                dt,
            );
            // Those who boarded: out of play as its driver, and the
            // vehicle to the pursuit's drivers, `CarPursue` at her.
            for (spawn, i, faction) in std::mem::take(&mut self.scene.people.boarded) {
                let (Some(spawn), Some(v)) = (spawn, self.scene.vehicles.get_mut(i)) else {
                    continue;
                };
                let Some((entity, _, _)) = v.spot else {
                    continue;
                };
                let at =
                    v.id.and_then(|id| world.physics.vehicle_transform(id))
                        .map_or(Vec3::ZERO, |m| m.transform_point3(Vec3::ZERO));
                if self.scene.people.board(&mut world.physics, spawn, true, at) {
                    v.crew = vec![("seat_driver".to_owned(), "Soldier".to_owned())];
                    let faction = faction.unwrap_or("Vza");
                    self.pursuers
                        .commandeer(entity, faction, v.spec.label.clone(), at);
                    eprintln!(
                        "minds: a {faction} soldier takes vehicle {i} to chase her (CarPursue)"
                    );
                }
            }
            self.social.step(
                &world.index,
                &world.destroyed,
                self.scene.source.as_mut(),
                &mut self.scene.people,
                focus,
                dt,
            );
            let (cars, which): (Vec<_>, Vec<usize>) = self
                .scene
                .vehicles
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let id = v.id?;
                    let at = world.physics.vehicle_transform(id)?;
                    let velocity = world.physics.vehicle_velocity(id);
                    Some(((at, velocity, v.spec.hull, v.spec.mass), i))
                })
                .unzip();
            self.scene.people.vehicles_near(&cars);
            let driven = self.scene.player.as_ref().and_then(|p| p.driving);
            self.scene.people.her_car = which.iter().position(|&i| Some(i) == driven);
            let run_over = self
                .scene
                .people
                .traffic(&cars, self.combat.damage_table.as_ref());
            self.scene.people.shove(&world.physics, dt);
            // The cars that hit someone, as scene vehicles, for her
            // disguise ([`crate::npc::VEHICLE_HIT_GIVES_AWAY`]).
            let hits = std::mem::take(&mut self.scene.people.vehicle_hits);
            self.vehicles_hit_someone
                .extend(hits.into_iter().filter_map(|c| which.get(c).copied()));
            if run_over > 0 {
                eprintln!("run over: {run_over} soldier(s) killed by a vehicle");
            }
        }
        split("game: people");
        // Whether her seat lets her be hurt (`bIsPlayerVulnerable`,
        // [`m2_engine::seats::shields_player`]).
        self.combat.her_seat_vulnerable = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| {
                let v = self.scene.vehicles.get(i)?;
                her_seat_of(v, self.ride.filter(|r| r.0 == i).map(|r| r.1))
            })
            .is_some_and(|s| s.flags.player_vulnerable);
        let scene = &mut self.scene;
        if self.on_foot
            && let (Some(world), Some(player)) = (&mut scene.world, &mut scene.player)
        {
            let mut field = Field {
                physics: &mut world.physics,
                player,
                people: &mut scene.people,
                vehicles: &mut scene.vehicles,
                arsenal: &scene.arsenal,
                explosives: &mut scene.explosives,
            };
            // Loose pieces coming down on the limp (0x8228B5F0), by the
            // template each goes as (#743).
            let props = &scene.props;
            for (who, damage, crushed) in self
                .combat
                .limp_crushes(&mut field, |d| props.crusher_of(d))
            {
                eprintln!(
                    "crush: {} takes {damage:.1} from a falling piece{}",
                    who.map_or("she".to_string(), |i| format!("person {i}")),
                    if crushed { " (a crusher)" } else { "" }
                );
            }
            crate::spans::time("on foot: combat", || {
                // Her weapons away (swimming, or put away by the scripts):
                // nothing to fire, aim or throw (the on-foot table's `Swim`
                // stance has no firing or aiming rows).
                // An emplaced gun she mans fires all the same (PmcCon031:
                // the scripts put her weapons away for its shooting range,
                // where the targets are brought down from its emplaced
                // guns; inferred from the scripts).
                // The 360's on-foot input (0x824333E0) puts both ammo boxes
                // up (`GuiShowAmmoCounter`) as the reload key or either
                // weapon switch is pressed: its input bits 0x80 (the reload
                // the Lua `Reload` calls), 0x200000 and 8 (the weapon equip
                // and stow `EquipWeapon` and `StowWeapon` call).
                if field.player.driving.is_none()
                    && (intent.trigger.reload
                        || intent.trigger.select.is_some()
                        || intent.trigger.next_explosive)
                {
                    self.combat.ammo_shown += 1;
                }
                let manning = self.combat.manned.is_some() && !field.player.swimming();
                let trigger =
                    trigger_allowed(field.player, manning, self.aboard.is_some(), intent.trigger);
                self.combat.step(&mut field, trigger, dt);
                limp_camera(&mut field, intent.look, dt);
            });
            crate::spans::time("on foot: vehicles hit her", || {
                self.combat.vehicles_hit_her(&mut field, dt);
            });
            world.destroyed.extend(
                scene
                    .explosives
                    .iter()
                    .filter(|e| e.gone && e.entity.is_none())
                    .map(|e| e.object),
            );
            // The cover service: one spot for each soldier who asked
            // ([`m2_engine::ai_cover`]).
            crate::spans::time("on foot: cover", || {
                serve_cover(world, &mut scene.people);
            });
            // Rounds' impacts and crashes as the AI's event stimuli
            // ([`m2_engine::stimulus`]).
            for s in &self.combat.struck {
                scene.people.stimuli.impact(s.at, None);
            }
            for (i, by_her) in std::mem::take(&mut self.combat.wrecked_now) {
                let Some(v) = scene.vehicles.get(i) else {
                    continue;
                };
                let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id)) else {
                    continue;
                };
                let hers = player.driving == Some(i);
                let side = v.crew.iter().find_map(|(a, b)| {
                    crate::npc::faction_of(a).or_else(|| crate::npc::faction_of(b))
                });
                let words = vehicle_words(&v.spec.kind, v.spec.mass);
                let hostile = side.is_some_and(|f| scene.people.hostile_to_pmc(f));
                self.combat
                    .remark_wreck(&v.spec.label, by_her, words.clone(), hostile);
                scene
                    .people
                    .vehicle_destroyed(at.transform_point3(Vec3::ZERO), words, hers, side);
                let near = at
                    .transform_point3(Vec3::ZERO)
                    .distance(player.character.position)
                    < crate::npc::DRAW_DISTANCE;
                // Her own seat, the wheel unless told, is none of theirs.
                let ride = self.ride.filter(|r| r.0 == i).map(|r| r.1);
                let her_seat =
                    hers.then(|| ride.unwrap_or_else(|| m2_assets::name_hash("seat_driver")));
                if near {
                    scene.seat_deaths.extend(crew_dies_outside(
                        &mut scene.people,
                        &scene.riders,
                        (i, &mut scene.vehicles[i]),
                        world,
                        (&self.script_seats, her_seat),
                    ));
                }
            }
            for (at, size) in self.combat.crashes.drain(..) {
                scene
                    .people
                    .stimuli
                    .crash(at, size, m2_engine::stimulus::CRASH_DIAGONAL, None);
            }
            self.combat
                .window_decals
                .append(&mut scene.people.window_decals);
            // Lists what stands round a story character a blast has just
            // reached, before it is moved, and writes down changes since.
            scene
                .people
                .watch
                .things(Some(world), &world.physics, &scene.props, &self.destruction);
            crate::spans::time("on foot: hit world", || {
                hit_world(
                    world,
                    &mut scene.props,
                    &mut scene.flights,
                    scene.install.as_ref(),
                    &mut self.placed,
                    &mut self.destruction,
                    &mut self.combat,
                );
            });
            // Blockers of soldiers' lines of fire, cleared as worth
            // shooting by the 360's test (0x822EFE48).
            for n in scene.people.npcs.iter_mut() {
                if let Some(b) = n.blocker.as_mut().filter(|b| !b.cleared) {
                    let round = n.gun.map_or(0.0, |g| g.damage);
                    let kind = crate::combat::round_kind(n.gun.and_then(|g| g.damage_key));
                    b.cleared =
                        self.destruction
                            .shootable_blocker(world, &scene.props, b.key, round, kind);
                    if b.cleared {
                        eprintln!(
                            "people: a soldier shoots {:?} in his way at {:.1}",
                            b.key, b.at
                        );
                    }
                }
            }
            // What lies within her reach ([`crate::mission::offer`]):
            // supplies and ammunition as she walks over them; a gun with the
            // use key, for its ammunition ("Take Ammo") where she carries one
            // that fires it, else taken up ("Equip").
            use crate::mission::Offer;
            let templates = &world.index.template_db;
            // What she walks over comes first, then a gun, then what she
            // would leave lying ([`pickup_rank`]).
            let chosen = scene
                .flights
                .within_by(player.character.position, None, |p| {
                    pickup_rank(templates, &self.combat, p)
                });
            let chosen_key = chosen.map(crate::flights::Pickup::key);
            let near = chosen.map(|p| {
                let refill = crate::mission::refill(templates, &self.combat, &p.what);
                let usable = usable_pickup(templates, &p.what, refill);
                let offer = crate::mission::offer(templates, &self.combat, &p.what);
                // Each pickup she stands at and leaves lying, once, with
                // why: what each record would go to and its room.
                if !usable && offer != Offer::Equip && self.refused.insert(p.key()) {
                    eprintln!(
                        "pickup: she leaves {} ({:#x}) at {:.1} lying ({offer:?}): {}",
                        templates.by_id(p.what.template).map_or("?", |t| t.0),
                        p.what.template,
                        p.at,
                        crate::mission::refusal(templates, &self.combat, &p.what),
                    );
                }
                (offer, usable)
            });
            let take = match near {
                Some((Offer::Walk, usable)) => usable,
                Some((Offer::TakeAmmo, usable)) => taking && usable,
                Some((Offer::Equip, _)) => taking,
                None => false,
            };
            if player.driving.is_none()
                && may_take(&self.combat, take)
                && let Some(p) = chosen_key.and_then(|k| scene.flights.take(k))
            {
                let walked = near.is_some_and(|n| n.0 != Offer::Equip);
                let from = p.from;
                if walked && let Some(effect) = taken_effect(templates, p.what.template) {
                    self.combat.game_fx.push(combat::GameFx {
                        template: combat::FxTemplate::Hash(effect),
                        at: p.at,
                        hold: None,
                        turn: None,
                        owner: None,
                        surface: None,
                    });
                }
                // Heard as its own sound set says it is taken (the ammo
                // box's beep: [`m2_engine::spawn_sound::TAKEN_EVENT`]).
                if walked {
                    self.combat.taken(p.at, p.what.template);
                }
                if p.what.is_money() {
                    eprintln!(
                        "pickup: she takes {} ({:#x}) at {:.1}: cash {}, fuel {}",
                        templates.by_id(p.what.template).map_or("?", |t| t.0),
                        p.what.template,
                        p.at,
                        p.what.cash,
                        p.what.fuel
                    );
                    self.earned.push((p.what.cash, p.what.fuel));
                } else {
                    take_up(
                        &mut self.combat,
                        &mut scene.flights,
                        &world.index.template_db,
                        player,
                        p,
                        walked,
                    );
                    // "Take Ammo" is the weapon's context action as
                    // "Equip" is: the 360 posts `PickupWeapon` (8768c3b1)
                    // to her for either before the pickup is settled
                    // (8228FE58), so she picks it up off the ground too.
                    // Of what she walks over nothing is posted to her.
                    if near.is_some_and(|n| n.0 == Offer::TakeAmmo) {
                        player.start_pickup();
                    }
                }
                // A placed one's prop comes down with it.
                if self.placed.is_pickup(from) {
                    self.placed
                        .taken(from, &mut scene.props, &mut world.physics);
                    self.picked_up.push(from);
                } else {
                    self.picked_up_loose.push((p.what.template, p.at));
                }
            }
            // A vehicle she drives over a vehicle's pickup takes it: a
            // repair mends it fully while hurt, a vehicle's ammunition
            // fills its weapons; then the pickup is gone (from the 360
            // code, 0x82290430; no pickup of the PC data is either).
            if may_take(&self.combat, true)
                && let Some(i) = player.driving
                && let Some(v) = scene.vehicles.get(i)
                && let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id))
            {
                let hurt = v.damage > 0.0;
                let templates = &world.index.template_db;
                let kind_of = |p: &crate::flights::Pickup| {
                    templates
                        .leavings
                        .pickups
                        .get(&p.what.template)
                        .and_then(|info| m2_engine::pickup::vehicle_takes(info.kind, hurt))
                };
                let found = scene
                    .flights
                    .within_by(
                        at.w_axis.truncate(),
                        Some((v.spec.bounds.1 - v.spec.bounds.0).length()),
                        |p| u8::from(kind_of(p).is_none()),
                    )
                    .and_then(|p| Some((p.key(), kind_of(p)?)));
                if let Some((key, take)) = found
                    && scene.flights.take(key).is_some()
                {
                    let v = &mut scene.vehicles[i];
                    match take {
                        m2_engine::pickup::VehicleTake::Repair => v.damage = 0.0,
                        m2_engine::pickup::VehicleTake::Rearm => v.rearm(),
                    }
                    eprintln!("pickup: her vehicle takes a {take:?}");
                }
            }
            // Off an emplaced gun once she is down, in a vehicle, or it
            // is gone with its layer.
            if let Some(m) = &self.combat.manned
                && (self.combat.down > 0.0
                    || player.driving.is_some()
                    || scene.props.get(m.entity).is_none_or(|(p, _)| p.wrecked))
            {
                scene.props.set_turned(m.entity, None);
                self.combat.manned = None;
            }
        }
        split("game: on foot");
        self.drop_pickups();
        // What the state layers place, as they come and go.
        if let Some(world) = &self.scene.world {
            self.placed.follow(&mut self.scene.props, &world.physics);
            let new = self.placed.sync(
                &self.scene.props,
                &mut self.scene.flights,
                &world.index.template_db,
                dt,
            );
            if new != crate::placed::Counts::default() {
                eprintln!(
                    "placed: {new:?} more stand; in play {:?}",
                    self.placed.counts()
                );
            }
        }
        let spots = &self.combat.rider_spots;
        self.placed.keep_taken(spots, &mut self.scene.people);
        split("game: pickups");
        crate::spans::time("strike: support lands", || self.support_impacts());
        self.strike_impacts(dt);
        self.run_particles(dt);
        split("game: effects");
        self.scene.tick(dt);
        self.raw.tick(&mut self.scene, dt);
        self.grapple_tick(dt);
        split("game: scene");
        // Flying the free camera, hers stands still.
        if self.tank_camera_log
            && self.on_foot
            && let (Some(world), Some(p)) = (&self.scene.world, &self.scene.player)
            && let Some(line) =
                crate::tank_camera_log::line(&world.physics, p, &self.scene.vehicles)
        {
            eprintln!("{line}");
        }
    }

    /// The grappling hook's line: the hook flies, or she is pulled in; on
    /// arrival the helicopter's hijack is handed the start.
    fn grapple_tick(&mut self, dt: f32) {
        if let Some(world) = &self.scene.world
            && let Some(&g) = world.index.template_db.grapple.values().next()
        {
            self.grapple.params = g;
        }
        let mut grapple = std::mem::take(&mut self.grapple);
        match grapple.tick(self, dt) {
            Some(crate::grapple::Outcome::Hooked { seconds, metres }) => {
                eprintln!("grapple: hooked {metres:.1} m away after {seconds:.2} s")
            }
            Some(crate::grapple::Outcome::Missed) => eprintln!("grapple: the hook missed"),
            Some(crate::grapple::Outcome::Arrived { seconds }) => {
                eprintln!("grapple: pulled to the entrance in {seconds:.2} s");
                self.grapple_handoff = true;
            }
            None => {}
        }
        self.grapple = grapple;
    }

    /// Puts the player in the model the scripts last dressed her in
    /// (`Player.SetOutfit`), if any is waiting: her body and clips
    /// reloaded from it, her health, place and what she holds kept.
    pub fn dress(&mut self, backend: &mut dyn m2_render::RenderBackend) {
        let Some(model) = self.outfit_wanted.take() else {
            return;
        };
        self.scene.outfit = Some(m2_assets::name_hash(&model));
        eprintln!("outfit: {} dressed as {model}", self.scene.hero);
        let hero = self.scene.hero;
        self.scene.load_hero(backend, hero);
    }

    /// Sets off the game's effects the fight asked for and runs them.
    fn run_particles(&mut self, dt: f32) {
        /// Where an effect's ground query starts, metres up (invented:
        /// above anything on the island).
        const GROUND_QUERY_TOP: f32 = 2000.0;
        if let Some(world) = self.scene.world.as_ref() {
            state_effects(world, &self.scene.explosives, &mut self.combat);
        }
        let asked = std::mem::take(&mut self.combat.game_fx);
        // The fires among what they set off ([`m2_engine::fire`]).
        if let Some(world) = self.scene.world.as_ref() {
            self.combat.start_fires(&asked, &world.index.template_db);
        }
        // The camera the ambient effects are kept about (taken level: the
        // camera has no roll).
        let (eye, forward) = self.listener();
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize_or(Vec3::Y);
        let scene = &mut self.scene;
        if let Some(p) = scene.particles.as_mut() {
            p.set_camera(eye, right, up, forward);
        }
        let (Some(p), Some(world)) = (scene.particles.as_mut(), scene.world.as_ref()) else {
            return;
        };
        let mut lit = spawned(&asked, &world.index.template_db);
        let created = p.take(asked, &world.index.template_db);
        lit.extend(
            created
                .iter()
                .flat_map(|&(id, _)| with_links(id, &world.index.template_db)),
        );
        // An object whose script sets the light when it activates (a
        // blast's, an air strike's effect) sets it as the satellite bomb's
        // does: the game runs every spawned object's `OnActivate`. One
        // already waiting with the same light isn't doubled.
        for template in lit {
            let light = self
                .object_lights
                .entry(template)
                .or_insert_with(|| template_light(&world.index.template_db, template));
            if let Some(light) = light
                && !self.script_lights.contains(light)
            {
                self.script_lights.push(light.clone());
            }
        }
        // What came into being is heard as its template's `SoundEffect`
        // says.
        self.combat.created(created);
        // The ground under the scripts' terrain effects: the first fixed
        // surface straight down from well above (inferred: the game asks
        // its ground query by x and z alone, 0x82194E20).
        let physics = &world.physics;
        p.run_terrain(&world.index.template_db, &|x, z| {
            let top = Vec3::new(x, GROUND_QUERY_TOP, z);
            physics
                .cast_ray(top, Vec3::NEG_Y, GROUND_QUERY_TOP * 2.0)
                .map(|(d, n)| (GROUND_QUERY_TOP - d, n))
        });
        p.log_washes(dt);
        // The effects on a vehicle or a prop take its transform this
        // frame (0x83656008's link table).
        let (vehicles, props) = (&scene.vehicles, &scene.props);
        p.follow(&|owner| match owner >> 40 {
            1 => {
                let i = usize::try_from(owner & 0xff_ffff_ffff).ok()?;
                let at = vehicles
                    .get(i)?
                    .id
                    .and_then(|id| physics.vehicle_transform(id))?;
                let (_, turn, place) = at.to_scale_rotation_translation();
                Some((place, turn))
            }
            2 => props
                .get(owner as u32)
                .map(|(prop, _)| (prop.position, prop.rotation)),
            _ => None,
        });
        // The effects with a wind force are pushed by the plants' push
        // sources (0x821D8D28): people walking, rotors, blasts.
        p.set_push_sources(&props.foliage);
        p.step(dt);
    }

    /// Those killed this tick, on foot or in a seat, whether they fought her
    /// or not (0x8228F170 asks only that they are no player), leave what their
    /// death script picks, what their template's `SpawnOnDeath`s name that
    /// is a pickup (as a broken crate's do), and the gun in their hands
    /// ([`gun_dropped`]), where they fell: the `VZ Soldier`'s `Assault Rifle`
    /// (8000436f) has its own `Pickup` records (an equipment record of
    /// radius 1.5, and 8 `Assault Rifle Bullet`) and the ak47's model, so
    /// the rifle a soldier dropped lies there to be taken (PC data,
    /// 2026-10-09).
    fn drop_pickups(&mut self) {
        let on_foot = self.scene.people.take_deaths().into_iter();
        let seated = std::mem::take(&mut self.scene.seat_deaths).into_iter();
        let deaths: Vec<_> = on_foot
            .map(|(at, spawn, who, fought)| (at, spawn, who, false, fought))
            .chain(seated.map(|(at, who, seated)| (at, None, Some(who), seated, true)))
            .collect();
        let Some(world) = &self.scene.world else {
            return;
        };
        let templates = &world.index.template_db;
        for (at, spawn, who, seated, fought) in deaths {
            // Their template, and its labels (the first contract's AT
            // defenders are heavy rocket soldiers). Their own, not the
            // layers' spawn's alone: one put out of a seat or made by the
            // scripts has no spawn there, and a spawner's is another's.
            let template = who.as_deref().or_else(|| {
                spawn
                    .and_then(|e| world.index.spawns.iter().find(|s| s.entity == e))
                    .and_then(|s| s.template.as_deref())
            });
            let id = template.and_then(|t| templates.id(t));
            if id.is_none() && !fought {
                continue;
            }
            let labels = id
                .and_then(|id| templates.leavings.labels.get(&id))
                .map_or(&[][..], Vec::as_slice);
            let is = |label: &str| labels.contains(&m2_assets::name_hash(label));
            let soldier = Soldier {
                heavy: is("HeavySoldier"),
                rocket: is("RocketSoldier"),
                machine_gun: is("MGSoldier"),
                seated,
            };
            // What the template names: its pickups on dying, and the gun
            // in its hands.
            let mut left = template.map_or_else(Vec::new, |t| crate::mission::leaves(templates, t));
            let name_of = |t: u32| templates.by_id(t).map_or("?", |t| t.0);
            let equipment = id
                .and_then(|id| templates.equipment.get(&id))
                .map_or(&[][..], Vec::as_slice);
            let carries: Vec<String> = equipment
                .iter()
                .map(|&w| format!("{} {}", name_of(w), crate::mission::records(templates, w)))
                .collect();
            let guns: Vec<_> = id
                .and_then(|id| gun_dropped(templates, id))
                .into_iter()
                .collect();
            eprintln!(
                "drop: a {}{} dies at {at:.1}; its template leaves [{}] and carries [{}]",
                template.unwrap_or("soldier"),
                if seated { " in a seat" } else { "" },
                left.iter()
                    .map(|l| name_of(l.template))
                    .collect::<Vec<_>>()
                    .join(", "),
                carries.join(", ")
            );
            for gun in &guns {
                eprintln!(
                    "drop: its {} ({:#x}, model {:x?}) falls with it, a pickup of reach {:.1}: \
                     taken up with {:?}, walked over for {}",
                    name_of(gun.template),
                    gun.template,
                    gun.model,
                    gun.reach,
                    gun.gives,
                    templates
                        .leavings
                        .pickups
                        .get(&gun.template)
                        .map_or_else(String::new, |p| format!("{:x?}", p.walked))
                );
            }
            left.extend(guns);
            // Only a template that runs the script counts a death and leaves
            // its pickup: no car's civilian driver, in the seat or out of
            // the wreck. One of no known template counts if they fought
            // her.
            let scripted = id.is_none_or(|id| templates.leavings.soldiers.contains(&id));
            if scripted
                && let Some(name) =
                    self.drops
                        .on_death(soldier, Some(self.combat.grenades), self.combat.hp)
            {
                match templates
                    .id(name)
                    .and_then(|id| crate::mission::pickup(templates, id))
                {
                    Some(what) => left.push(what),
                    None => eprintln!("drop: {name} isn't a pickup"),
                }
            }
            for what in left {
                self.dropped += 1;
                eprintln!(
                    "drop: a soldier leaves {} {} at {at:.1}; for her now {:?} (her {} fires {})",
                    name_of(what.template),
                    crate::mission::records(templates, what.template),
                    crate::mission::refill(templates, &self.combat, &what),
                    self.combat.rifle.name,
                    self.combat.rifle.ammo.map_or("?", |a| name_of(a.template))
                );
                self.scene.flights.leave(crate::flights::Pickup {
                    from: DROPPED + self.dropped,
                    what,
                    at: at + Vec3::Y * 0.1,
                    yaw: 0.0,
                });
            }
        }
    }

    /// Her support call this tick ([`crate::support`]): on foot, the
    /// support key, the use key and fire go to it while it is under way,
    /// and the view's steering; what is left of `intent` is hers.
    fn call_support(&mut self, mut intent: Intent, dt: f32) -> Intent {
        let her = self
            .scene
            .player
            .as_ref()
            .filter(|p| self.on_foot && p.landed && p.driving.is_none() && !p.down);
        let aboard = self
            .scene
            .player
            .as_ref()
            .is_some_and(|p| self.on_foot && p.driving.is_some() && !p.down);
        let at = her
            .map(|p| p.character.position)
            .unwrap_or(self.camera.position);
        let hp = self.combat.hp;
        // Lasing, the point the crosshair is on.
        let aim_at = match (her, &self.scene.world) {
            (Some(p), Some(world)) if self.support.lasing() => Some(Combat::aim_point(
                &world.physics,
                &self.scene.people,
                p,
                None,
            )),
            _ => None,
        };
        // The d-pad's up or down, whatever else it does here (the
        // support's on foot), also asks all the HUD's counters up
        // ([`crate::gamehud::SHOW_ALL_COUNTERS`]); in a vehicle that is all
        // it does (the 360's vehicle input 0x8242E7A0 sends
        // `ShowAllCounters` on either and moves her to no other seat).
        if intent.trigger.support || intent.trigger.support_down || intent.trigger.seat {
            self.combat.counters_shown += 1;
        }
        let gate = support::Gate {
            cinematic: self.cinematic,
            hq: self.in_hq,
            leaping: her.is_some_and(Player::leaping),
            carrying: her.is_some_and(|p| p.carrying),
            subduing: her.is_some_and(|p| p.subduing.is_some()),
        };
        let call = match her {
            Some(_) => Call {
                aim_at,
                no_menu: gate.no_menu(),
                shut: gate.shut(),
                menu: intent.trigger.support,
                menu_down: intent.trigger.support_down,
                // At the menu or the view, the jump (the pad's A, which
                // the texts' `[confirm]` shows) confirms as well.
                use_pressed: intent.use_pressed || (intent.jump && self.support.busy()),
                fire: intent.trigger.fire,
                steer: intent.walking(),
                other: intent.trigger.reload || intent.trigger.melee,
                select: intent.trigger.select.is_some(),
                hurt: crate::support::hit_cancels(self.support_hp, hp),
                pda: intent.trigger.pda,
            },
            // In a vehicle only the PDA opens: the game's car layout keeps
            // Back on the PDA (`tControlMap`'s `car`, [`crate::pad`]).
            None if aboard => Call {
                pda: intent.trigger.pda,
                ..Call::default()
            },
            None => Call::default(),
        };
        self.support_hp = hp;
        let before = self.support.busy();
        let was_menu = self.support.phase == support::Phase::Menu;
        // In a vehicle, down or flying the camera, a call is dropped; down
        // or flying the camera the PDA is shut as well.
        if her.is_none() && self.support.phase != support::Phase::Idle {
            self.support.phase = support::Phase::Idle;
        }
        if her.is_none() && !aboard && self.support.pda {
            self.support.pda = false;
            self.support.posts.push(support::PDA_CLOSE);
        }
        self.support.step(call, at, dt);
        // Her camera's shake steps with the game (the 360's camera step,
        // 0x824BC528), from where she sees.
        if let Some(p) = self.scene.player.as_ref() {
            self.shake_view = self
                .support
                .shake_step(dt, p.eye(), p.camera_forward(), 1.0);
        }
        self.combat.designator = self.support.holding() || self.support.looking().is_some();
        // The menu open, or shut by this very press. The press alone is the
        // menu's: fire or the stick held on is hers from the next tick, so
        // a trigger that used an item and is still down then fires her gun.
        // From the 360 code: the on-foot handler starts a gun on the held
        // word of the trigger under its own mask (0x824352F8, 0x824354D0),
        // needs no fresh press for it, and the menu's claim goes with its
        // layer (0x824386F0, 0x8243A398).
        let menu = !self.support.pda
            && match self.support.phase {
                support::Phase::Menu => true,
                support::Phase::Idle => was_menu,
                _ => false,
            };
        if before || self.support.busy() {
            // The designator in her hands or looking through the satellite,
            // she stands, and fire is the satellite's. The menu takes its
            // own buttons and leaves her the rest, but for a scene, whose
            // layer (0x12, mask 0x7FFFFE) lies between the menu's and hers
            // and takes it. The laser designator is a gun in her hands: she
            // walks, looks and aims about with it, and fire is the laser's.
            // From the 360 code: her gun's own update runs it (0x8227F958,
            // 0x823911F0), and no known caller of 0x824384D8 adds a
            // layer over the on-foot one for it; nor does its script touch
            // her controls. That she walks with it is inferred. The
            // rest she has with a gun (throw, bash, reload) is still
            // withheld here.
            let asked = intent;
            intent = if menu && !self.cinematic {
                support::left_by_menu(intent)
            } else {
                Intent::default()
            };
            if self.support.lasing() {
                intent = support::left_by_laser(asked);
            }
        }
        intent
    }

    /// What the support brought down this step: the bomb on what it
    /// first meets at the spot, its blast through the fight, and what
    /// comes loose thrown (the sturdy too).
    fn support_impacts(&mut self) {
        if self.support.landed.is_empty() {
            return;
        }
        let scene = &mut self.scene;
        let (Some(world), Some(player)) = (&mut scene.world, &mut scene.player) else {
            return;
        };
        let high = player.character.position.y + BOMB_DROP;
        for impact in self.support.landed.clone() {
            let Vec2 { x, y: z } = impact.at();
            let top = Vec3::new(x, high, z);
            let at = world
                .physics
                .cast_ray(top, Vec3::NEG_Y, BOMB_DROP * 2.0)
                .map_or(Vec3::new(x, player.character.position.y, z), |(d, _)| {
                    top - Vec3::Y * d
                });
            let mut field = Field {
                physics: &mut world.physics,
                player,
                people: &mut scene.people,
                vehicles: &mut scene.vehicles,
                arsenal: &scene.arsenal,
                explosives: &mut scene.explosives,
            };
            match impact {
                Impact::Bomb(_) => {
                    eprintln!("support: the bomb lands at {at:.1}");
                    let blasts = bomb_blasts(&world.index.template_db, at);
                    self.combat
                        .bomb(&mut field, at, blasts.first().map(|b| b.push));
                    self.combat.last_push = blasts.first().map(|b| b.push);
                    if let Some(light) = blast_light(&world.index.template_db, BOMB_BLAST) {
                        self.script_lights.push(light);
                    }
                    let pushes: Vec<BlastPush> =
                        blasts.first().map(|b| b.push).into_iter().collect();
                    // What stands round a story character, for the log,
                    // before the blast moves it.
                    scene.people.watch.things(
                        Some(world),
                        &world.physics,
                        &scene.props,
                        &self.destruction,
                    );
                    let thrown = blast_loose(world, &mut scene.props, &pushes, true);
                    self.combat.threw(thrown, false);
                    if let Some(install) = &scene.install {
                        for blast in blasts {
                            self.destruction
                                .blast(world, &mut scene.props, Some(install), blast);
                        }
                    }
                }
                Impact::Final(_) => {
                    let push = explosion(&world.index.template_db, &[combat::fx::FINAL])
                        .map(|e| of_explosion(e, at).push);
                    self.combat.final_strike(&mut field, at, push);
                }
            }
            world.destroyed.extend(
                scene
                    .explosives
                    .iter()
                    .filter(|e| e.gone && e.entity.is_none())
                    .map(|e| e.object),
            );
        }
    }

    /// Air strikes fly on; each piece of ordnance gone off makes the
    /// blasts its template leaves, through the fight, throwing what is
    /// loose. The bursts stay in [`Scene::strikes`] for the scripts.
    fn strike_impacts(&mut self, dt: f32) {
        let scene = &mut self.scene;
        let (Some(world), Some(player)) = (&mut scene.world, &mut scene.player) else {
            return;
        };
        let before = scene.strikes.burst.len();
        let mut lap = crate::spans::Lap::new();
        scene.strikes.step(&world.physics, dt);
        lap.mark("strike: flight");
        let fresh: Vec<_> = scene.strikes.burst[before..].to_vec();
        let ride = player.driving.and_then(|i| scene.vehicles.get(i)?.guid);
        for (guid, template, at) in fresh {
            let hers = scene.strikes.hers(guid, ride);
            let ordnance = &world.index.template_db.ordnance;
            let (ids, infos): (Vec<u32>, Vec<_>) = template
                .map(|t| ordnance.blasts_of(t))
                .unwrap_or_default()
                .iter()
                .filter_map(|b| ordnance.blasts.get(b).map(|i| (*b, i)))
                .unzip();
            let blasts: Vec<(f32, f32, f32)> = infos
                .iter()
                .map(|b| (b.radius, b.damage, b.min_damage))
                .collect();
            let details: Vec<u32> = infos.iter().map(|b| b.detail).collect();
            // Each one's own `DamageKey` (0x82291440).
            let explosions = &world.index.template_db.explosions;
            let kind = |id: &u32| explosions.get(id).map(|e| e.kind).filter(|&k| k != 0);
            let kinds: Vec<Option<u32>> = ids.iter().map(kind).collect();
            // The strongest push of those going off together
            // ([`crate::destruct::together`]).
            let push = infos
                .iter()
                .max_by(|a, b| a.force.total_cmp(&b.force))
                .map(|b| BlastPush {
                    at,
                    radius: b.radius,
                    force: b.force,
                });
            let mut field = Field {
                physics: &mut world.physics,
                player,
                people: &mut scene.people,
                vehicles: &mut scene.vehicles,
                arsenal: &scene.arsenal,
                explosives: &mut scene.explosives,
            };
            let was = (!hers).then(|| self.combat.by_another(&field));
            // The first is the blast itself; the rest (its frag) reach
            // further with the same push.
            if let Some(&(radius, damage, least)) = blasts.first() {
                self.combat.blast(
                    &mut field,
                    at,
                    radius,
                    damage,
                    least,
                    (
                        ids.first().copied(),
                        kinds[0],
                        details.first().copied(),
                        push,
                    ),
                );
            }
            for (((&(radius, damage, least), &id), &kind), &detail) in
                blasts.iter().zip(&ids).zip(&kinds).zip(&details).skip(1)
            {
                self.combat.harm_at(
                    &mut field,
                    at,
                    radius,
                    damage,
                    least,
                    (id, kind, Some(detail)),
                );
            }
            self.combat.hers_again(&mut field, was);
            lap.mark("strike: harm");
            scene
                .people
                .watch
                .things(Some(world), &world.physics, &scene.props, &self.destruction);
            if let (Some(reach), Some(push)) = (blasts.iter().map(|b| b.0).reduce(f32::max), push) {
                let big = reach >= combat::BOMB.0;
                let thrown = blast_loose(world, &mut scene.props, &[push], big);
                self.combat.threw(thrown, !hers);
            }
            lap.mark("strike: thrown loose");
            // They wear down what they reach here: the fight's own look at
            // what went off ([`hit_world`]) is already over this step, and
            // the next starts without them.
            let (wears, later) = strike_blasts(&world.index.template_db, &ids, at);
            self.destruction.others_strike = !hers;
            for blast in wears {
                self.destruction
                    .blast(world, &mut scene.props, scene.install.as_ref(), blast);
            }
            self.destruction.others_strike = false;
            for (after, blast) in later {
                self.combat.set_off_after(at, after, Some(blast), hers);
            }
            world.destroyed.extend(
                scene
                    .explosives
                    .iter()
                    .filter(|e| e.gone && e.entity.is_none())
                    .map(|e| e.object),
            );
            lap.mark("strike: worn down");
        }
    }

    /// The game to save; `None` without an island or player. The 360's
    /// record holds who she is, her cash and fuel and the scripts' data
    /// (filled in by [`crate::mission::MissionLink`]), not her place, health,
    /// weapons, the vehicles or the dead ([`crate::save`]).
    pub fn save(&self) -> Option<SaveGame> {
        self.scene.world.as_ref()?;
        self.scene.player.as_ref()?;
        Some(SaveGame::of(self.scene.hero))
    }

    /// The world's part of a load, the retry's included, as the 360 does
    /// it before the scripts are handed their data (from the 360 code:
    /// the reset 0x8230C740, in its order): the pursuit given up
    /// (0x82236410 restores its defaults), her camera's modifiers zeroed
    /// (`Camera_ResetModifiers` 0x824BB868), she is put on foot where she
    /// is and out of survival mode (0x822A1280, 0x8243AED8), the rounds in
    /// flight dropped (`World_ClearRemovalList` 0x822975E0) and the
    /// effects with them (the library's reset). The rest is the scripts'
    /// `LoadSingleton`. The AI agents' reset (0x822F8868), the helicopter
    /// waves (0x8223B390) and the scripts' spawns among the transients
    /// (`World_RemoveTransients` 0x82211670) are the script side's
    /// (`ScriptWorld::reset_for_load`); its removals reach here as
    /// `Command::Remove` ahead of this. The engine's own transients here
    /// go too: the road traffic (made at 0x82265810) and the passers-by
    /// (0x8226C3C4), each marked with flag 0x40 that the transients'
    /// removal takes. She is put out of her seat first, so a road car
    /// she drove goes with the rest (on the 360 she keeps her own flag
    /// clear, 0x82211598, and a car is not under her). So do the wrecks'
    /// chunks: the debris manager's pieces are marked as they start
    /// (`Debris_Activate` 0x82209B40) and its pools emptied (0x8220A838).
    /// Not ported: the hidden list's reset (0x8220A6E8; the alpha hides no
    /// dead objects that way). Logs what went.
    pub fn reset_for_load(&mut self) {
        // Dead or down, she is up as the load begins (inferred: a Retry
        // plays on with her alive; how the 360 gets there is not traced).
        if self.combat.down > 0.0 {
            self.combat.down = 0.0;
            self.combat.hp = self.combat.max_hp;
            self.combat.died = false;
            if let Some(player) = &mut self.scene.player {
                player.down = false;
                player.aiming = false;
                player.firing = false;
            }
        }
        self.combat.revive_hp = None;
        self.combat.fanfare_waiting = false;
        // The scripts that handed her a smoke, or had a call of hers under
        // way, are gone with the load: a throw or a menu begun before it is
        // no longer hers (inferred: a designator is an object spawned for
        // her, 0x82290898, and the load takes the transients).
        self.combat.put_weapons_away();
        self.combat.smoke = None;
        self.support.phase = support::Phase::Idle;
        // The scripts that put it up are gone with the load.
        self.arrival = None;
        self.stopped = false;
        self.pda_paused = false;
        self.pda_refused = false;
        let chased = self.scene.people.pursuit.len();
        self.scene.people.pursuit.clear();
        self.support.shake.reset();
        self.support.shake_at.clear();
        self.shake_view = Default::default();
        let seated = self
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_some());
        if let Some(player) = &mut self.scene.player {
            if player.driving.take().is_some() {
                let at = player.character.position;
                player.drop_at(at);
            }
            player.chase_target = None;
            self.ride = None;
            self.on_foot = true;
        }
        let cars = self.roads.remove_for_load(
            &mut self.scene.vehicles,
            self.scene.world.as_mut().map(|w| &mut w.physics),
        );
        let walkers = match &mut self.scene.world {
            Some(w) => self.scene.people.remove_walkers(&mut w.physics),
            None => 0,
        };
        let chunks = std::mem::take(&mut self.scene.chunks).len();
        let survival = std::mem::take(&mut self.combat.survival);
        self.combat.survival_beat = false;
        // The vehicles may be taken out below: their turrets' motion goes
        // with them (it is kept by their index).
        self.combat.turret_motion.clear();
        self.traffic.tell_again();
        let rounds = self.combat.drop_rounds();
        let effects = self
            .scene
            .particles
            .as_mut()
            .map_or(0, crate::particles::ParticleDraw::drop_all);
        eprintln!(
            "load reset: {chased} pursuits given up, camera modifiers zeroed, seated {seated}, \
             survival {survival}, {rounds} rounds and {effects} effects dropped, \
             {cars} road vehicles, {walkers} passers-by and {chunks} debris chunks removed"
        );
    }

    /// The entrance of vehicle `guid` nearest `her` that has a seat free
    /// for a prisoner ([`crate::ride::stow_seat`]), and the vehicle's
    /// centre, world space (for the checks that drive her).
    pub fn stow_entrance(&self, guid: u32, her: Vec3) -> Option<(Vec3, Vec3)> {
        let w = self.scene.world.as_ref()?;
        let v = self.scene.vehicles.iter().find(|v| v.guid == Some(guid))?;
        let at = w.physics.vehicle_transform(v.id?)?;
        let door = v
            .spec
            .entrances
            .iter()
            .filter(|(e, _)| {
                crate::ride::stow_seat(crate::ride::Ride::of(v), Some(e.name)).is_some()
            })
            .map(|(_, local)| at.transform_point3(*local))
            .min_by(|a, b| a.distance(her).total_cmp(&b.distance(her)))?;
        Some((door, at.w_axis.truncate()))
    }

    /// Parking is finished: every vehicle loaded is parked, or the search
    /// gave up.
    pub fn parking_done(&self) -> bool {
        self.park_tries >= PARK_TRIES || !self.scene.vehicles.iter().any(parkable)
    }

    /// What the HUD shows, its words from `strings` (the game's English
    /// strings, once the scripts have read them).
    pub fn hud_info(&self, strings: Option<&m2_assets::StringTable>) -> HudInfo {
        let player = self.scene.player.as_ref();
        // The island-wide tiles (nearby detail streams in quietly), its
        // vehicles and people, or her arrival: the loading screen's.
        let loading = match &self.scene.world {
            Some(w) if w.stats().tiles + w.stats().failed < w.index.tiles.len() => true,
            Some(_) if self.scene.vehicles_loading() => true,
            _ => self.arrival.is_some(),
        };
        let driving = player.and_then(|p| p.driving).and_then(|i| {
            let v = self.scene.vehicles.get(i)?;
            let speed = self.driving().map_or(0.0, |d| d.1);
            // In a gunner's or passenger's seat, so marked.
            let label = match self.combat.seat {
                0 => v.spec.label.clone(),
                combat::NO_GUN => format!("{} (passenger)", v.spec.label),
                _ => format!("{} (gunner)", v.spec.label),
            };
            Some((label, speed, v.wrecked))
        });
        // What the crosshair is on: on foot, or in a vehicle with a gun.
        let crosshair = match (&self.scene.world, player) {
            (Some(w), Some(p)) if self.combat.down <= 0.0 && !self.dialog_up && !self.cinematic => {
                crosshair_point(
                    &w.physics,
                    &self.scene.people,
                    &self.scene.vehicles,
                    (p, self.combat.seat),
                    self.on_foot,
                    self.combat.manned.as_ref(),
                )
            }
            _ => None,
        };
        let can_enter = match (&self.scene.world, player) {
            (Some(w), Some(p)) if p.driving.is_none() && p.landed => entrance_pick(
                &w.physics,
                &self.scene.vehicles,
                (&self.hijack_only, &self.unusable),
                p,
                self.last_vehicle,
                &[],
                None,
            )
            .and_then(|(i, entrance)| {
                let db = &w.index.template_db;
                let v = &self.scene.vehicles[i];
                let spec = &v.spec;
                // Carrying a prisoner: `StowHvt` where a seat is free, else
                // nothing (`Player_PickUseAction` 0x82432F68).
                let action = if p.carrying {
                    crate::ride::stow_seat(crate::ride::Ride::of(v), entrance)?;
                    crate::action_prompt::Action::StowHvt
                } else {
                    crate::action_prompt::vehicle_action(&approach(
                        db,
                        &self.scene.people,
                        v,
                        entrance,
                    )?)
                };
                let key = db.localized_keys(&spec.label, spec.model).first().copied();
                Some((
                    vehicle_name(db, strings, &spec.label, spec.model),
                    action.kind(),
                    action.text(key),
                    entrance_place(&w.physics, v, entrance),
                ))
            }),
            _ => None,
        };
        // What the use key takes, as the game words it.
        let prompt = match (&self.scene.world, player) {
            (Some(w), Some(p))
                if p.driving.is_none() && p.landed && self.on_foot && self.combat.down <= 0.0 =>
            {
                use crate::action_prompt::Action as Prompt;
                use crate::mission::Offer;
                let db = &w.index.template_db;
                let word = |key: u32, english: &str| {
                    strings
                        .and_then(|s| s.strings.get(&key).cloned())
                        .unwrap_or_else(|| english.to_owned())
                };
                match offered_gun(db, &self.combat, &self.scene.flights, p.character.position) {
                    Some(lying) => match crate::mission::offer(db, &self.combat, &lying.what) {
                        // Walked over, unworded.
                        Offer::Walk => None,
                        // With room for it or not, as the key takes it.
                        Offer::TakeAmmo => Some((
                            word(TAKE_AMMO, "Take Ammo"),
                            Prompt::TakeAmmo,
                            None,
                            lying.at,
                        )),
                        Offer::Equip => Some((
                            word(EQUIP, "Equip %s").replace(
                                "%s",
                                &shown_name(db, strings, lying.what.template, lying.what.gun),
                            ),
                            Prompt::PickupWeapon,
                            shown_key(db, lying.what.template, lying.what.gun),
                            lying.at,
                        )),
                    },
                    None if self.combat.manned.is_none() => self
                        .placed
                        .in_search(
                            &self.scene.props,
                            db,
                            p.character.position,
                            p.eye(),
                            p.camera_forward(),
                        )
                        .map(|(m, _)| {
                            (
                                word(USE, "Use %s")
                                    .replace("%s", &shown_name(db, strings, m.template, None)),
                                Prompt::Use,
                                shown_key(db, m.template, None),
                                m.pivot,
                            )
                        }),
                    None => None,
                }
            }
            _ => None,
        };
        // What lies by her or the vehicle in reach: the one she faces, as
        // the use key takes it ([`crate::action_prompt::faced`]).
        let prompt = match (prompt, &can_enter, player) {
            (Some(p), Some((.., Some(car))), Some(her)) => {
                let to_car = crate::action_prompt::faced(
                    her.eye(),
                    her.camera_forward(),
                    her.character.position,
                    &[p.3, *car],
                ) == Some(1);
                (!to_car).then_some(p)
            }
            (p, ..) => p,
        };
        HudInfo {
            playing: self.on_foot && player.is_some(),
            // In a vehicle, the health box shows the vehicle's.
            hp: player
                .and_then(|p| p.driving)
                .and_then(|i| self.scene.vehicles.get(i))
                .map_or(self.combat.hp_percent(), ParkedVehicle::health),
            down: self.combat.down > 0.0,
            weapon: self.combat.weapon,
            rifle: self.combat.rifle.name.clone(),
            second: self.combat.second,
            launcher: self.combat.launcher.name.clone(),
            grenades: self.combat.explosive_shown().1,
            explosive: match self.combat.explosive_shown().0 {
                "Grenade" => String::new(),
                name => name.to_owned(),
            },
            // At an emplaced gun, its rounds.
            rounds: match (&self.combat.manned, self.combat.weapon) {
                (Some(m), _) => Some(combat::Rounds {
                    clip: m.rounds,
                    stored: 0,
                }),
                (None, Weapon::Rifle) => Some(self.combat.rifle_rounds),
                (None, Weapon::GrenadeLauncher | Weapon::Rpg) => self.combat.launcher_rounds,
            }
            .map(|r| (r.clip, r.stored)),
            // Looking through the satellite, its own overlay is shown.
            prompt: self
                .context
                .as_ref()
                .filter(|_| self.on_foot && !self.input_locked && !self.cinematic)
                .map(|(_, text)| text.clone())
                .or(prompt.as_ref().map(|p| p.0.clone()))
                .filter(|_| !self.support.busy()),
            homing: self.combat.homing().map(|lock| {
                let physics = &self.scene.world.as_ref()?.physics;
                let (id, share) = lock?;
                Some((share, physics.vehicle_transform(id)?.w_axis.truncate()))
            }),
            // The engine's own prompt, for the game's HUD: what the use
            // key takes, else the vehicle to get into (the alpha's order;
            // the 360 picks the one she faces).
            action: prompt
                .map(|(_, a, key, _)| (a.kind(), a.text(key)))
                .or_else(|| can_enter.as_ref().map(|c| (c.1, c.2.clone())))
                // In a helicopter up high, its bail-out prompt (plain).
                .or_else(|| {
                    use crate::action_prompt::Action as Prompt;
                    (self.exit_confirm.shown() && player.is_some_and(|p| p.driving.is_some()))
                        .then(|| (Prompt::Exit.kind(), Prompt::Exit.text(None)))
                })
                .filter(|_| self.on_foot && self.context.is_none())
                .filter(|_| !self.input_locked && !self.cinematic && !self.support.busy()),
            context_action: self
                .context
                .as_ref()
                .filter(|_| self.on_foot && !self.input_locked && !self.cinematic)
                .filter(|_| !self.support.busy())
                .map(|(_, text)| self.context_script.as_ref().unwrap_or(text).clone()),
            hijack_keys: None,
            driving,
            crosshair: crosshair.filter(|_| self.support.looking().is_none()),
            can_enter: can_enter.map(|c| c.0).filter(|_| !self.support.busy()),
            loading,
            scene: crate::loading::Scene {
                loads: self.loads_left(),
                placements: self.placements,
                updates: self.scene.updates,
                paused: self.photo.is_some(),
            },
            support: self
                .support
                .hud(player.map_or(self.camera.position.y, |p| p.character.position.y)),
            hero: self.scene.hero,
            pickups: player.map_or_else(Vec::new, |p| {
                self.scene
                    .flights
                    .marker_points(p.character.position, crate::pickup_marker::NEAR_HER)
                    .into_iter()
                    .filter_map(|(at, lying)| {
                        Some(crate::pickup_marker::PickupMarker {
                            at,
                            icon: lying.what.icon?,
                            flat: lying.what.icon_flat,
                        })
                    })
                    .collect()
            }),
            entrance_markers: match (&self.scene.world, player) {
                // None while she rides anything: a hijack has her in the
                // vehicle's `InVehicle` stance with the controls off, and
                // the 360 queues none then (82376A48).
                (Some(w), Some(p)) if p.driving.is_none() && !self.input_locked => {
                    entrance_markers(
                        &w.physics,
                        &w.index.template_db,
                        &self.scene,
                        (&self.hijack_only, &self.unusable),
                        (
                            p.character.position,
                            crate::entrance_marker::reach(p.binoculars.is_some()),
                        ),
                    )
                }
                _ => Vec::new(),
            },
            her_at: player.map(|p| p.character.position),
            binoculars: player.is_some_and(|p| p.binoculars.is_some()),
            ..HudInfo::default()
        }
    }

    /// Puts the player in the nearest vehicle within `reach` metres (any
    /// distance for `f32::INFINITY`). False if there is none.
    pub fn enter_nearest(&mut self, reach: f32) -> bool {
        let (Some(world), Some(player)) = (&self.scene.world, &mut self.scene.player) else {
            return false;
        };
        player.driving = nearest(
            &world.physics,
            &self.scene.vehicles,
            (&self.hijack_only, &self.unusable),
            player,
            reach,
        );
        player.landed |= player.driving.is_some();
        let Some(i) = player.driving else {
            return false;
        };
        self.take_from_driver(i);
        true
    }

    /// She sits in vehicle `i`'s driver's seat, as the use key has it:
    /// whoever drove it is put out.
    pub fn take_from_driver(&mut self, i: usize) {
        let (Some(world), Some(player)) = (&self.scene.world, &self.scene.player) else {
            return;
        };
        let db = &world.index.template_db;
        let out = take_seat(&mut self.scene.vehicles[i]);
        // No entrance is known here, so whether a door is in the way is not
        // either (inferred: one is).
        self.robbed = (!out.is_empty()).then_some(i);
        let out = out
            .into_iter()
            .map(|who| {
                let model = db.get(&who).and_then(|t| t.model);
                (who, model)
            })
            .collect();
        put_out(
            &mut self.scene.people,
            &self.scene.riders,
            &self.scene.vehicles[i],
            &world.physics,
            i,
            out,
            player.character.position,
        );
    }

    /// She has hijacked vehicle `i`: the foes still in its other seats get
    /// out ([`crate::ride::foes_aboard`]), as they do when she takes one by
    /// the use key. The hijack's scripts see to its driver alone. Those the
    /// contract's scripts seated are left to the mission ([`Self::taken`]).
    pub(crate) fn foes_get_out(&mut self, i: usize) {
        // An action hijack has the one thrown out speak, not her
        // (`Vehicle.HijackComplete` 0x82347AD8 to 0x822F2EC8).
        self.robbed = None;
        let Some(v) = self.scene.vehicles.get_mut(i) else {
            return;
        };
        let ride = crate::ride::Ride::of(v);
        let foes = crate::ride::foes_aboard(ride, &self.scene.people);
        let foes = foes.into_iter().map(Some).collect();
        let (seats, scripts) =
            crate::ride::split_script_seats(ride, v.guid, &self.script_seats, foes);
        self.taken = v.guid.map(|g| (g, scripts));
        let out = crate::ride::empty_seats(&mut v.crew, &seats);
        if out.is_empty() {
            return;
        }
        eprintln!(
            "hijack: {} foe(s) get out of the {}: {out:?}",
            out.len(),
            v.spec.label
        );
        let (Some(world), Some(player)) = (&self.scene.world, &self.scene.player) else {
            return;
        };
        let db = &world.index.template_db;
        let out = out
            .into_iter()
            .map(|who| {
                let model = db.get(&who).and_then(|t| t.model);
                (who, model)
            })
            .collect();
        put_out(
            &mut self.scene.people,
            &self.scene.riders,
            &self.scene.vehicles[i],
            &world.physics,
            i,
            out,
            player.character.position,
        );
    }

    /// Loads the first of `models` that drives and parks it near her, as
    /// the vehicles she starts with are.
    pub fn park_more(&mut self, models: Vec<CatalogueEntry>) {
        self.scene.load_parked(models);
        self.park_tries = 0;
        self.park_wait = 0.0;
    }

    /// The vehicle being driven: its position and speed (m/s).
    pub fn driving(&self) -> Option<(Vec3, f32)> {
        let world = self.scene.world.as_ref()?;
        let i = self.scene.player.as_ref()?.driving?;
        let id = self.scene.vehicles.get(i)?.id?;
        let at = world.physics.vehicle_transform(id)?;
        Some((
            at.transform_point3(Vec3::ZERO),
            world.physics.vehicle_speed(id),
        ))
    }

    /// The nearest vehicles to `ear` someone else drives, as their engines
    /// are heard ([`crate::sound::ENGINES_TRACKED`]).
    pub fn others_engines(&self, ear: Vec3) -> Vec<crate::sound::HeardEngine> {
        let Some(world) = self.scene.world.as_ref() else {
            return Vec::new();
        };
        let driven = self.scene.player.as_ref().and_then(|p| p.driving);
        let mut near: Vec<(f32, crate::sound::HeardEngine)> = self
            .scene
            .vehicles
            .iter()
            .enumerate()
            .filter(|&(i, v)| driven != Some(i) && self.engine_running(i, v))
            .filter_map(|(i, v)| {
                let set = *self.scene.engine_sets.get(&v.spec.model)?;
                let id = v.id?;
                let p = &world.physics;
                let place = p.vehicle_transform(id)?;
                let at = place.w_axis.truncate();
                (set != 0).then_some((
                    at.distance(ear),
                    crate::sound::HeardEngine {
                        id: i,
                        at,
                        set,
                        speed: p.vehicle_speed(id),
                        top: self.engine_top(v),
                        // As for her own engine ([`Game::engine`]).
                        revs: p.vehicle_gear(id).map(|(_, rpm)| (rpm / 8000.0).min(1.0)),
                        slide: p.vehicle_velocity(id).dot(place.x_axis.truncate()),
                        surface: m2_engine::surface::tyre_class(p.vehicle_ground(id, 5.0)),
                        braking: crate::sound::others_brake(v.spec.tracked, p.vehicle_braking(id)),
                        reversing: p.vehicle_rolling(id) < 0.0,
                        airborne: p.vehicle_gear(id).is_some()
                            && p.vehicle_grounded(id, true) == Some(false),
                        gain: self.engine_gain(v, &world.index.template_db),
                    },
                ))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(crate::sound::ENGINES_TRACKED);
        near.into_iter().map(|n| n.1).collect()
    }

    /// Whether vehicle `i` (`v`) runs its engine for others to hear: a
    /// driver in its crew, or driven by the island's traffic (on a path or
    /// on the roads) or after a foe. In the 360 every vehicle that drives has a driver in its seat
    /// (0x822772B0 runs its engine while one is); the port's traffic
    /// drives vehicles whose templates list no crew (the pirates' `Mark
    /// (PR)` at their HQ), which were therefore silent.
    pub fn engine_running(&self, i: usize, v: &crate::scene::ParkedVehicle) -> bool {
        v.engine_on(self.traffic.patrols(v) || self.roads.owns(v) || self.assaults.holds(i))
    }

    /// The speed a vehicle's engine cue measures its speed against: its
    /// sound set's top gear's `MaxVelocity`, as the 360's engine
    /// controllers divide by (0x823696E8, 0x82369518;
    /// [`m2_engine::sound_gears`]); else (a set the table lacks, or no
    /// world) its physics `MaxSpeed`, else 14 m/s tracked or 32 wheeled
    /// (invented).
    fn engine_top(&self, v: &crate::scene::ParkedVehicle) -> f32 {
        self.scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.sound_gearbox_for_model(v.spec.model))
            .and_then(|g| g.top_speed())
            .filter(|&t| t > 0.0)
            .or(v.spec.tuning.max_speed)
            .unwrap_or(if v.spec.tracked { 14.0 } else { 32.0 })
    }

    /// The vehicle being driven's engine: its sound bank (the one its
    /// template names, else one for its kind), speed and throttle. A wreck
    /// has none.
    pub fn engine(&self) -> Option<crate::sound::EngineInput> {
        let i = self.scene.player.as_ref()?.driving?;
        let v = self.scene.vehicles.get(i).filter(|v| !v.wrecked)?;
        let (_, speed) = self.driving()?;
        let bank = self
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.engine_for_model(v.spec.model))
            .unwrap_or_else(|| {
                m2_assets::name_hash(crate::sound::engine_bank(&v.spec.kind, &v.spec.label))
            });
        let set = self
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.engine_set_for_model(v.spec.model))
            .unwrap_or(0);
        let physics = self.scene.world.as_ref().map(|w| &w.physics);
        let gears = self
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.sound_gearbox_for_model(v.spec.model));
        let id = v.id;
        let mut input = crate::sound::EngineInput {
            throttle: self.throttle,
            horn: self.honking,
            heavy: heavy_horn(&v.spec.kind, &v.spec.label, v.spec.tracked),
            load_time: gears.map(|g| g.load_transition_time),
            gain: self
                .scene
                .world
                .as_ref()
                .map_or(1.0, |w| self.engine_gain(v, &w.index.template_db)),
            ..crate::sound::EngineInput::standing(bank, set, self.engine_top(v))
        };
        if let (Some(p), Some(id)) = (physics, id) {
            input.moved(p, id, gears);
        }
        input.speed = speed;
        Some(input)
    }

    /// Vehicle `v`'s engine gain over its cue's: [`Game::semi_gain`] for
    /// a semi (its engine bank `veh_semi`, its template's or its kind's),
    /// else 1.
    fn engine_gain(&self, v: &ParkedVehicle, db: &Templates) -> f32 {
        let semi = m2_assets::name_hash("veh_semi");
        let bank = db.engine_for_model(v.spec.model).unwrap_or_else(|| {
            m2_assets::name_hash(crate::sound::engine_bank(&v.spec.kind, &v.spec.label))
        });
        if bank == semi { self.semi_gain } else { 1.0 }
    }

    /// The horn presses since the last call (the faction gates, the
    /// disguise and the friendly soldiers hear each one).
    /// The mission vehicles that sank since the last call (their
    /// `VehicleSinking` physics event).
    pub fn take_sunk(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.sunk_guids)
    }

    /// Vehicles in the water `dt` seconds more: each but a boat with a
    /// quarter or more of its box under water counts its time there,
    /// and once that reaches its template's `Buoyancy` delay (5 s
    /// without one) it sinks: it stays whole (the 360's sinking only takes
    /// its lift; Xenia: 100/100 for 60 s on the bottom), she is put out
    /// with 100 of her health gone ([`Combat::sank_out`]) if she is in it, and a mission vehicle's
    /// `VehicleSinking` goes to the scripts. From the 360 code: the time,
    /// the share and the event ([`m2_engine::durability::Buoyancy`]). The
    /// boats float by their own hulls here ([`m2_engine::Physics`]'s
    /// boats) and are left to them.
    fn sink(&mut self, dt: f32) {
        use m2_engine::durability::SINK_SHARE;
        let Some(world) = &mut self.scene.world else {
            return;
        };
        let mut sinking = Vec::new();
        for (i, v) in self.scene.vehicles.iter().enumerate() {
            if v.spec.is_boat() {
                continue;
            }
            let Some(id) = v.id else {
                continue;
            };
            let Some(at) = world.physics.vehicle_transform(id) else {
                continue;
            };
            let share = under_water(&world.physics, v, at);
            // A helicopter's rotor reads the same share (its water
            // action's, 0x821A2010: over a quarter, it is in the water).
            if v.spec.is_helicopter() {
                world.physics.set_rotor_water(id, share);
            }
            if v.wrecked || self.sunk.contains(&i) || share < SINK_SHARE {
                continue;
            }
            let t = self.in_water.entry(i).or_insert(0.0);
            *t += dt;
            let after = world
                .index
                .template_db
                .buoyancy_for(&v.spec.label)
                .sink_after;
            if *t >= after {
                sinking.push((i, *t));
            }
        }
        for (i, t) in sinking {
            self.sunk.insert(i);
            self.in_water.remove(&i);
            let v = &mut self.scene.vehicles[i];
            eprintln!(
                "sink: the {} has been in the water {t:.1} s: it sinks{}",
                v.spec.label,
                v.guid
                    .map_or(String::new(), |g| format!(" (VehicleSinking for {g:#x})"))
            );
            if let Some(g) = v.guid {
                self.sunk_guids.push(g);
            }
            if let Some(p) = self.scene.player.as_mut()
                && p.driving == Some(i)
            {
                self.combat.sank_out();
                let seat = self.ride.filter(|r| r.0 == i).map(|r| r.1);
                get_out(&world.physics, &self.scene.vehicles[i], seat, p);
                self.ride = None;
            }
        }
    }

    /// Forgets what is kept by index of the vehicles whose slot another
    /// has taken ([`Scene::reused_since`]): a new car is not sunk, nor
    /// smokes, nor has a foe, because the last one did.
    fn forget_reused(&mut self) {
        for i in self.scene.reused_since(&mut self.reused_seen) {
            self.in_water.remove(&i);
            self.sunk.remove(&i);
            self.beds_told.remove(&i);
            self.last_vehicle = self.last_vehicle.filter(|&l| l != i);
            self.disguise_shots = self.disguise_shots.filter(|s| s.0 != i);
            self.aimed = self.aimed.filter(|a| a.0 != i);
            self.stow = self.stow.filter(|s| s.0 != i);
            self.deck_watch = self.deck_watch.filter(|d| d.0 != i);
            self.combat.forget_vehicle(i);
            self.assaults.forget_vehicle(i);
            self.grapple.forget_vehicle(i);
            self.scene.people.forget_vehicle(i);
            self.scene.props.forget_vehicle(i);
            if let Some(p) = self.scene.particles.as_mut() {
                p.let_go(combat::vehicle_owner(i));
            }
        }
    }

    /// Whether vehicle `i` has sunk ([`Game::sink`]), and how long it has
    /// been a quarter or more under the water.
    pub fn sunk(&self, i: usize) -> bool {
        self.sunk.contains(&i)
    }
    pub fn in_water(&self, i: usize) -> f32 {
        self.in_water.get(&i).copied().unwrap_or(0.0)
    }

    pub fn take_honks(&mut self) -> u32 {
        std::mem::take(&mut self.honks)
    }

    /// Switches between walking and flying (a developer's aid, `--dev`).
    /// Flying starts from the player's camera, and not while the scripts
    /// have her controls off; walking takes up her body where it was left
    /// (or where the scripts moved it meanwhile), not where the camera is:
    /// on foot she lands there again once the ground around it has
    /// streamed back in.
    pub fn toggle_fly(&mut self) {
        let Some(player) = &mut self.scene.player else {
            return;
        };
        if self.on_foot {
            if self.input_locked {
                eprintln!("free camera: not while the scripts have her controls off");
                return;
            }
            self.camera.position = player.eye();
            self.camera.yaw = player.yaw;
            self.camera.pitch = player.pitch;
        } else if player.driving.is_none() && player.landed {
            player.drop_at(player.character.position);
        }
        self.on_foot = !self.on_foot;
    }

    /// The road graph of the island's roads with a lane of traffic and
    /// their junctions ([`m2_engine::gps_route::RoadGraph::build`]), made
    /// once the world is there. **Inferred:** a junction's road slots are
    /// its first four roads named (the 360 reads its first four slots;
    /// the index keeps the named ones of six).
    pub fn road_graph(&mut self) -> Option<std::sync::Arc<m2_engine::gps_route::RoadGraph>> {
        if self.road_graph.is_none() {
            let index = &self.scene.world.as_ref()?.index;
            let graph = m2_engine::gps_route::RoadGraph::of_world(
                &index.roads,
                &index.junctions,
                &index.junction_links,
            );
            eprintln!(
                "gps: road graph of {} junctions and {} roads",
                graph.nodes.len(),
                graph.edges.len()
            );
            self.road_graph = Some(std::sync::Arc::new(graph));
        }
        self.road_graph.clone()
    }

    pub fn walking(&self) -> Option<&crate::player::Player> {
        self.scene.player.as_ref().filter(|_| self.on_foot)
    }

    /// The heading of the camera the frame is seen from ([`Self::view`]),
    /// radians as [`FlyCamera::yaw`]: the HUD's compass and minimap turn
    /// with it.
    pub fn view_heading(&self) -> f32 {
        view_heading(self.walking(), &self.camera)
    }

    /// Lays a mission script's light over the region's (`Graphics.
    /// Atmosphere.End`); the values not drawn here. `None`: a change of
    /// higher priority is running, and the light is kept off.
    pub fn script_light(&mut self, light: &ScriptAtmosphere) -> Option<Vec<String>> {
        let Some(default) = self
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.atmosphere.as_ref())
        else {
            return Some(Vec::new());
        };
        let unused = self.sky.script(default, light)?;
        self.restart_ambient();
        Some(unused)
    }

    /// Deletes the ambient effects and starts the light's target's again,
    /// as `End` does when it applies (from the 360 code, 0x8224D650 called
    /// from 0x82319288), as a change of region or record does too.
    fn restart_ambient(&mut self) {
        let (Some(world), Some(p)) = (&self.scene.world, self.scene.particles.as_mut()) else {
            return;
        };
        let Some(default) = &world.index.atmosphere else {
            return;
        };
        let ambient = self.sky.target(default).ambient;
        let started = p.set_ambient(&ambient, &world.index.template_db);
        eprintln!("atmosphere: a script's light: {started} ambient effects started again");
    }

    /// The light now and whether it is easing, for the scripts
    /// (`Graphics.Atmosphere.GetValue`, `IsInterpolating`).
    pub fn light_now(&self) -> Option<(m2_engine::atmosphere::Atmosphere, bool)> {
        let default = self.scene.world.as_ref()?.index.atmosphere.as_ref()?;
        Some((self.sky.current(default), self.sky.interpolating()))
    }

    /// Moves the light on to the atmosphere region the player is in.
    fn update_sky(&mut self, dt: f32) {
        let focus = self.focus();
        let Some(world) = &self.scene.world else {
            return;
        };
        let Some(default) = &world.index.atmosphere else {
            return;
        };
        let regions = &world.index.atmosphere_regions;
        let mut applied = false;
        for (left, light) in &mut self.script_lights {
            *left -= dt;
            if *left <= 0.0 {
                let unused = self.sky.script(default, light);
                applied |= unused.is_some();
                eprintln!(
                    "atmosphere: a blast's script sets the light (restored over {:?} s; not drawn: {unused:?})",
                    light.restore
                );
            }
        }
        self.script_lights.retain(|(left, _)| *left > 0.0);
        // Its `End` starts the ambient effects again (0x8224D650).
        if applied && let Some(p) = self.scene.particles.as_mut() {
            let ambient = self.sky.target(default).ambient;
            let started = p.set_ambient(&ambient, &world.index.template_db);
            eprintln!("atmosphere: a script's light: {started} ambient effects started again");
        }
        let changed = self.sky.update(default, regions, focus, dt);
        self.screen_scroll
            .step(&self.sky.current(default).screen, dt);
        if let Some(now) = changed {
            match now {
                Some((r, s)) => {
                    let (region, (_, a)) = (&regions[r], &regions[r].settings[s]);
                    eprintln!(
                        "atmosphere: region {} record {s} (light time {}, intensity {}, light {:?}, tone {:?}, coverage {}, tone map {:?})",
                        region.name,
                        a.light_time[0],
                        a.light_intensity,
                        a.light_color,
                        a.tone,
                        a.coverage,
                        a.tone_map
                    );
                }
                None => eprintln!("atmosphere: the island's default"),
            }
            // The new record's ambient effects replace the last's.
            let ambient = match now {
                Some((r, s)) => regions[r].settings[s].1.ambient,
                None => default.ambient,
            };
            if let Some(p) = self.scene.particles.as_mut() {
                let started = p.set_ambient(&ambient, &world.index.template_db);
                eprintln!("atmosphere: {started} ambient effects started");
            }
        }
    }

    /// Puts atmosphere region `region` (a script's guid for it) on its
    /// record named `setting`, as `ChangeLineRegionSetting` does.
    pub fn atmosphere_setting(&mut self, region: u32, setting: &str) {
        let Some(world) = &self.scene.world else {
            return;
        };
        if !self
            .sky
            .choose(&world.index.atmosphere_regions, region, setting)
        {
            eprintln!("atmosphere: no region {region:08x} with a record {setting}");
        }
    }

    /// Where the world streams around.
    /// Whether vehicle `i` stands in the water: a quarter or more of its
    /// box under it, counting towards its sinking, or sunk ([`Game::sink`]).
    pub fn vehicle_in_water(&self, i: usize) -> bool {
        self.in_water.contains_key(&i) || self.sunk.contains(&i)
    }

    /// Steps the foliage-push sources ([`m2_engine::foliage_push`]): her
    /// and the people on foot (`PersonPush`, 5 m), each helicopter by its
    /// rotor over its ground point (`HeliPush`, 40 m), then each prop with
    /// wind parts takes the push at it ([`crate::props::Props::blow`]).
    /// Each blast holds a slot for its life (`BlastSource`, 2 s), taken as
    /// it goes off.
    fn blow_foliage(&mut self, dt: f32) {
        use m2_engine::foliage_push::{BlastSource, PersonPush};
        let props = &mut self.scene.props;
        let pool = &mut props.foliage;
        props.blast_pushes.retain_mut(|b| b.step(pool, dt));
        for (at, radius, force) in self.combat.foliage_blasts.drain(..) {
            if let Some(b) = BlastSource::new(&mut props.foliage, at, radius, force) {
                props.blast_pushes.push(b);
            }
        }
        let Some(world) = &self.scene.world else {
            return;
        };
        let mut walkers: Vec<(usize, Vec3, f32)> = self
            .scene
            .people
            .npcs
            .iter()
            .enumerate()
            .map(|(i, n)| (i, n.character.position, n.character.velocity.length()))
            .collect();
        if let Some(p) = self.scene.player.as_ref().filter(|_| self.on_foot) {
            walkers.push((
                usize::MAX,
                p.character.position,
                p.character.velocity.length(),
            ));
        }
        let here: HashSet<usize> = walkers.iter().map(|w| w.0).collect();
        let gone: Vec<usize> = (props.walker_pushes.keys())
            .filter(|k| !here.contains(k))
            .copied()
            .collect();
        for k in gone {
            if let Some((p, _)) = props.walker_pushes.remove(&k)
                && let Some(id) = p.id
            {
                props.foliage.remove(id);
            }
        }
        for (k, at, speed) in walkers {
            let (push, last) = props
                .walker_pushes
                .entry(k)
                .or_insert((PersonPush::default(), at));
            let moved = *last != at;
            *last = at;
            push.step(&mut props.foliage, at, moved, speed);
        }
        let mut washes = Vec::new();
        for (i, v) in self.scene.vehicles.iter().enumerate() {
            let Some(spin) = v.id.and_then(|id| world.physics.rotor_speed(id)) else {
                continue;
            };
            let Some(at) =
                v.id.and_then(|id| world.physics.vehicle_transform(id))
                    .map(|m| m.w_axis.truncate())
            else {
                continue;
            };
            // Its ground point: straight below it (invented: the 360's
            // ground query 0x8218C7A0 is not decoded), else where it is.
            let hit =
                v.id.and_then(|id| world.physics.cast_ray_past(at, Vec3::NEG_Y, 200.0, id));
            let ground = hit.map_or(at, |(d, _)| at - Vec3::Y * d);
            props
                .rotor_pushes
                .entry(i)
                .or_default()
                .step(&mut props.foliage, ground, spin);
            // Its rotor wash, every frame while low (0x8218C508). Over
            // the sea (no ground hit, or ground under the sea level) the
            // water twin at the surface (inferred: the 360 sets its water
            // flag when its ground query finds no ground).
            let sea = world.physics.sea_at(ground.x, ground.z);
            let water = hit.is_none() || sea.is_some_and(|s| ground.y < s);
            let surface = sea.map_or(ground.y, |s| ground.y.max(s));
            if let Some((template, radius)) =
                m2_engine::particles::rotor_wash(at.y - surface, spin, water)
            {
                washes.push(m2_game::script_effects::TerrainEffect {
                    template,
                    radius,
                    density: m2_engine::particles::ROTOR_WASH_DENSITY,
                    at: [ground.x, surface, ground.z],
                });
            }
        }
        if let Some(p) = self.scene.particles.as_mut() {
            p.wash_asks.extend(washes);
        }
        let swapped = props.blow(&props.foliage.clone(), dt);
        if swapped > 0 && std::env::var("M2_LOG_FOLIAGE").as_deref() == Ok("on") {
            eprintln!(
                "foliage: {swapped} plants swapped sets; {} push sources",
                props.foliage.sources().count()
            );
        }
    }

    pub fn focus(&self) -> Vec3 {
        match self.walking() {
            Some(p) => p.character.position,
            None => self.camera.position,
        }
    }

    /// Where sound is heard from: the camera's position and direction.
    pub fn listener(&self) -> (Vec3, Vec3) {
        match self.walking() {
            Some(p) => (p.eye(), p.camera_forward()),
            None => (self.camera.position, self.camera.forward()),
        }
    }

    /// Where the frame is seen from: her camera (shaken by a bomb close
    /// by), the satellite's while she looks through it, or the free one.
    pub fn view(&self, fov: f32, aspect: f32) -> View {
        // The scripts' field of view: the game's own (the configured one
        // here) moved by as much as the scripted one is from the game's
        // default, so a player's wider setting stays wider under it
        // (the offset is the port's; at the default setting it is the
        // game's value itself).
        let fov = fov + (self.fov_blend.current[0] - m2_engine::projection::FOV).to_degrees();
        let shot = self
            .shot
            .as_ref()
            .and_then(|s| s.view)
            .or(self.script_view.map(|(eye, forward)| (eye, eye + forward)));
        let photo = self.photo.as_ref().map(|p| p.camera.view(aspect));
        let mut view = match (self.walking(), shot) {
            // Photo mode's camera, over every other.
            _ if photo.is_some() => photo.unwrap_or_default(),
            // A scene's shot of the scripts' (the HQ's briefings).
            (Some(_), Some((eye, at))) => FlyCamera::looking_at(eye, at).view(fov, aspect),
            (p, _) => match p {
                Some(p) => match self.support.looking() {
                    Some(at) => support::satellite_view(at, p.character.position.y, aspect),
                    None => p.view(fov, aspect),
                },
                None => self.camera.view(fov, aspect),
            },
        };
        // The scripts' near and far distances (not the satellite's view,
        // which has its own).
        let [near, far] = self.near_far_blend.current;
        if self.support.looking().is_none()
            && [near, far] != [m2_engine::projection::NEAR, m2_engine::projection::FAR]
        {
            view = view.with_near_far(near, far);
        }
        // The camera's shake ([`m2_engine::camera_shake`]): its turns about
        // x, y and z, and its shift sideways and up, put on the view.
        let shaken = self.shake_view;
        if shaken != m2_engine::camera_shake::ShakeView::default()
            && self.support.looking().is_none()
            && self.photo.is_none()
        {
            let [x, y, z] = shaken.turn;
            let [sx, sy] = shaken.shift;
            view.view = Mat4::from_translation(Vec3::new(-sx, -sy, 0.0))
                * Mat4::from_rotation_x(x)
                * Mat4::from_rotation_y(y)
                * Mat4::from_rotation_z(z)
                * view.view;
        }
        // The island's own ambient light, sunlight strength, haze and
        // clouds.
        if let Some(world) = &self.scene.world {
            if let Some(a) = world.index.atmosphere {
                let now = self.sky.apply(&a, &mut view.lighting);
                // `M2_ATMO_TRACE=on` logs the light about every half
                // second, to follow a change between records.
                if std::env::var("M2_ATMO_TRACE").is_ok_and(|v| v == "on") {
                    use std::sync::atomic::{AtomicU32, Ordering};
                    static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
                    let since = self.sky.since_change();
                    let tick = (since * 2.0) as u32;
                    if LAST.swap(tick, Ordering::Relaxed) != tick {
                        eprintln!(
                            "atmosphere trace {:.1} s into the change: light {:?} li {:.3} tone {:?} darkness {:.1} coverage {:.3} time {:.3} inscatter {:.2} mono {:?} sun {:?} eye {:?}",
                            since,
                            now.light_color,
                            now.light_intensity,
                            now.tone,
                            now.cloud_darkness,
                            now.coverage,
                            now.light_time[0],
                            now.inscattering,
                            now.monochrome,
                            now.sun_direction(),
                            view.view.inverse().z_axis.truncate(),
                        );
                    }
                }
            }
            view.lighting.clouds.noise = world.cloud_noise;
            view.lighting.flare_map = world.sun_flare;
            view.lighting.focus = self.focus.current;
            // The light's screen overlay. The records name one texture,
            // `global_rain`, which is the one loaded: another is not drawn.
            if let (Some(a), Some(map)) = (world.index.atmosphere, world.screen_rain) {
                let s = self.sky.current(&a).screen;
                if s.texture == m2_assets::name_hash("global_rain") {
                    view.lighting.screen_overlay = Some(m2_render::ScreenOverlay {
                        map,
                        velocity: self.screen_scroll.velocity(&s),
                        colour: s.colour_rgba(),
                        blend: m2_render::OverlayBlend::from_type(s.kind),
                    });
                }
            }
        }
        finish(&mut view.lighting);
        post_override(&mut view.lighting);
        if self.support.looking().is_some() {
            satellite_look(&mut view.lighting);
        }
        self.picture.apply(&mut view.lighting);
        // The game's motion blur, beating in her survival mode.
        view.lighting.motion_blur = self.combat.motion_blur;
        // The lamps the layers place, then the effects' lights (a blast's
        // flash, a fire).
        let eye = view.view.inverse().w_axis.truncate();
        let mut lights = Vec::new();
        if let Some(w) = &self.scene.world {
            let people = &self.scene.people;
            lights.extend(w.index.lamps.iter().filter_map(|l| {
                let level = l.level(l.at.distance(eye));
                (level > 0.0 && people.layer_in(l.layer)).then(|| PointLight {
                    position: l.at,
                    color: l.spec.color * level,
                    inner: l.spec.inner,
                    outer: l.spec.outer,
                })
            }));
        }
        if let Some(p) = &self.scene.particles {
            lights.extend(p.point_lights());
        }
        view.lighting.point_lights = lights_in_view(&view, eye, lights);
        view
    }
}

/// The lights of `lights` a frame from `eye` draws: those whose reach is in
/// view (the 360 tests each one's box against the camera's, 0x821F94B0),
/// in the order they came, and where there are more than
/// [`POINT_LIGHTS`] the nearest of them.
fn lights_in_view(
    view: &View,
    eye: Vec3,
    mut lights: Vec<PointLight>,
) -> [PointLight; POINT_LIGHTS] {
    let frustum = m2_engine::Frustum::from_view_proj(view.projection * view.view);
    lights.retain(|l| l.outer > 0.0 && frustum.sees(l.position, l.outer));
    if lights.len() > POINT_LIGHTS {
        let mut away: Vec<f32> = lights.iter().map(|l| l.position.distance(eye)).collect();
        away.sort_by(f32::total_cmp);
        let farthest = away[POINT_LIGHTS - 1];
        lights.retain(|l| l.position.distance(eye) <= farthest);
    }
    let mut out = [PointLight::default(); POINT_LIGHTS];
    for (slot, light) in out.iter_mut().zip(lights) {
        *slot = light;
    }
    out
}

/// How far the world is drawn for the menus' View Distance (10 to 100, as
/// their setters clamp it): placed models, props and ground scatter out
/// to their usual reach at 100, a quarter of it at 10, in a line between
/// (invented: the game's own distances for it are not known).
pub fn view_distance_scale(v: f64) -> f32 {
    let t = (v.clamp(10.0, 100.0) - 10.0) / 90.0;
    (0.25 + 0.75 * t) as f32
}

impl Game {
    /// Draws the world as far as the menus' View Distance says
    /// ([`view_distance_scale`]).
    pub fn set_view_distance(&mut self, v: f64) {
        let scale = view_distance_scale(v);
        let usual = m2_engine::WorldSettings::default();
        if let Some(world) = &mut self.scene.world {
            let s = &mut world.settings;
            s.object_distance = usual.object_distance * scale;
            s.prop_distance = usual.prop_distance * scale;
            s.scatter_distance = usual.scatter_distance * scale;
        }
    }
}

/// The menus' picture options as the frame takes them: Brightness (0 to
/// 100, 50 as the game is lit) and the advanced video screen's shadows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub brightness: f64,
    pub shadows: bool,
}

impl Default for Picture {
    fn default() -> Self {
        Self {
            brightness: 50.0,
            shadows: true,
        }
    }
}

impl Picture {
    /// Brightness scales the tone-mapped frame's light by `0.5 +
    /// brightness / 100`: half at 0, as lit at 50, half as much again at
    /// 100. Shadows off, the sun casts none.
    ///
    /// From the 360 code: the saved `videoBrightness` byte times 0.01
    /// (0x8239E338; 0.5 at start-up, 0x8256D1B0) becomes the composite's
    /// `imageParams.z = (1 - b) * 0.5 + b * 1.5`, which its shader (the
    /// PC's 526) multiplies the luminance by after the tone map's
    /// compression, where our composite multiplies by the grade. Not
    /// established: the slider's range (the byte could hold more than
    /// 100; our menu runs the game's own script, which gives 0 to 100).
    pub fn apply(&self, lighting: &mut m2_render::Lighting) {
        let b = (self.brightness.clamp(0.0, 100.0) / 100.0) as f32;
        lighting.grade *= 0.5 + b;
        if !self.shadows {
            lighting.shadow_distance = 0.0;
        }
    }
}

/// The satellite's picture, as the first contract's videos show it: grey,
/// its colours nearly gone, and grainy. Grey and grain are matched by eye
/// to the videos, not read from the game.
fn satellite_look(lighting: &mut m2_render::Lighting) {
    // The game's tone map takes the monochrome ramp, the fitted pass its
    // saturation.
    lighting.monochrome = Some(Vec4::new(0.46, 0.46, 0.44, 0.9));
    lighting.monochrome_ramp = None;
    lighting.saturation *= 0.1;
    lighting.grain = 0.07;
}

/// The finishing pass, fitted to footage of the game: whole-frame
/// brightness, saturation, warmth and shade against sunlight from PC
/// footage of the jungle, held back where the strongest fit made the
/// AMX-30 too dark and orange against console footage of it. The game runs
/// a tone map of its own (see [`game_tone_map`]).
fn finish(lighting: &mut m2_render::Lighting) {
    if game_tone_map() && lighting.tone_map.is_some() {
        // The game's own, no fitted pass.
        lighting.exposure = 1.0;
        return;
    }
    lighting.tone_map = None;
    lighting.exposure = 0.9;
    lighting.contrast = 1.35;
    lighting.saturation = 1.5;
    lighting.grade *= Vec3::new(1.3, 0.95, 0.7);
    // The eye adapts as the game's does (its atmospheres set a target
    // luminance and how much of the way to adapt): dusk and shade are
    // brought up part of the way. Key, strength and speed are fitted.
    lighting.adaptation = Some(m2_render::Adaptation {
        key: ADAPT_KEY,
        strength: 0.5,
        speed: 1.5,
        limits: [0.5, 4.0],
    });
}

/// Frames are finished with the game's own adaptation and tone map from
/// the atmosphere's settings; `M2_TONEMAP=fit` uses the earlier pass fitted
/// to footage instead, for comparison.
fn game_tone_map() -> bool {
    static GAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GAME.get_or_init(|| std::env::var("M2_TONEMAP").map_or(true, |v| v != "fit"))
}

/// The frame's average luminance (before exposure) that adaptation leaves
/// as it is: about the island's sunlit town by day.
const ADAPT_KEY: f32 = 0.25;

/// `M2_POST=exposure=0.8,bloom=0.35,threshold=1,contrast=1.3,
/// saturation=1.6,grade=1.05/1/0.9,haze=1,inscatter=1,density=4,
/// key=0.25,adapt=0.7,mono=1` sets the finishing pass and haze by hand (any
/// subset; `haze` and `inscatter` scale the scattering and the light it
/// adds, `density` replaces the air's thickness near the ground, `key`
/// and `adapt` are the adaptation's key and strength, 0 for none, `mono`
/// scales how much the game's monochrome ramp takes), for
/// matching reference frames.
fn post_override(lighting: &mut m2_render::Lighting) {
    static POST: std::sync::OnceLock<Vec<(String, Vec<f32>)>> = std::sync::OnceLock::new();
    let settings = POST.get_or_init(|| {
        let Ok(s) = std::env::var("M2_POST") else {
            return Vec::new();
        };
        s.split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                let v: Vec<f32> = v.split('/').filter_map(|x| x.trim().parse().ok()).collect();
                Some((k.trim().to_owned(), v))
            })
            .collect()
    });
    for (k, v) in settings {
        match (k.as_str(), v.as_slice()) {
            ("exposure", [x]) => lighting.exposure = *x,
            ("bloom", [x]) => lighting.bloom = *x,
            ("threshold", [x]) => lighting.bloom_threshold = *x,
            ("contrast", [x]) => lighting.contrast = *x,
            ("saturation", [x]) => lighting.saturation = *x,
            ("grade", [r, g, b]) => lighting.grade = Vec3::new(*r, *g, *b),
            ("haze", [x]) => {
                lighting.haze.rayleigh *= *x;
                lighting.haze.mie *= *x;
            }
            ("inscatter", [x]) => lighting.haze.inscattering *= *x,
            ("density", [x]) => lighting.haze.density = *x,
            ("key", [x]) => {
                if let Some(a) = &mut lighting.adaptation {
                    a.key = *x;
                }
            }
            ("mono", [x]) => {
                if let Some(m) = &mut lighting.monochrome {
                    m.w *= *x;
                }
            }
            ("adapt", [x]) => {
                if let Some(a) = &mut lighting.adaptation {
                    a.strength = *x;
                }
            }
            _ => {}
        }
    }
}

/// How close she must be to a vehicle's door (or side) to get in, metres.
const REACH: f32 = 4.0;

/// A weapon she leaves for another lies this far to her right, metres.
const LEFT_BESIDE: f32 = 0.6;

/// What she takes from a pickup: a weapon is taken up in the launcher's
/// place (what she carried there left lying beside her, to be taken
/// back), ammunition goes with its weapon. One `walked` over (not taken
/// with the use key) gives only its ammunition, a weapon's too.
fn take_up(
    combat: &mut Combat,
    flights: &mut crate::flights::Flights,
    templates: &m2_engine::Templates,
    player: &mut Player,
    p: crate::flights::Pickup,
    walked: bool,
) {
    let rounds = p.what.gives.map_or(0, |(_, n)| n);
    let Some(weapon) = p.what.weapon.filter(|_| !walked) else {
        let refill = crate::mission::refill(templates, combat, &p.what);
        combat.take_supplies(refill, p.what.health);
        eprintln!(
            "pickup: she takes {} ({:#x}) at {:.1}: {} rounds for her {}, {} for her {}, \
             {} grenades, {} C4, {} mines, {} health; she has {}+{}, {:?}, {} grenades, \
             {} C4, {} mines",
            templates.by_id(p.what.template).map_or("?", |t| t.0),
            p.what.template,
            p.at,
            refill.rifle,
            combat.rifle.name,
            refill.launcher,
            combat
                .second
                .map_or("nothing", |_| combat.launcher.name.as_str()),
            refill.grenades,
            refill.charges,
            refill.mines,
            p.what.health,
            combat.rifle_rounds.clip,
            combat.rifle_rounds.stored,
            combat.launcher_rounds.map(|r| (r.clip, r.stored)),
            combat.grenades,
            combat.charges,
            combat.mines
        );
        return;
    };
    let spec = p.what.gun.and_then(|g| templates.arms.weapons.get(&g));
    let gun = match (spec, weapon) {
        (Some(spec), _) => combat.stock(spec),
        (None, Weapon::GrenadeLauncher) => combat.gl.clone(),
        (None, Weapon::Rpg) => combat.rpg.clone(),
        (None, Weapon::Rifle) => combat.carbine.clone(),
    };
    let set = gun.feel.sound_set;
    let left = combat
        .equip_gun(gun, rounds)
        .map(|(g, n)| (g.slot(), n, g.template, g.model_hash, g.name));
    // Taken up with the use key, she picks it up off the ground
    // (`PickupWeapon`); walked over, it is just had.
    if !walked {
        player.start_pickup();
    }
    // Its sound set's `equip_pickup` cue.
    combat.cue_sound(crate::combat::Sound::Pickup { set });
    eprintln!(
        "pickup: she takes up the {} ({:#x}) at {:.1} with {rounds} rounds{}",
        spec.map_or(format!("{weapon:?}"), |s| s.name.clone()),
        p.what.template,
        p.at,
        match &left {
            Some((_, 0, _, _, name)) => format!(", leaving her {name}"),
            Some((_, n, _, _, name)) => format!(", leaving her {name} with {n} rounds"),
            None => String::new(),
        }
    );
    let Some((left, kept, gun, model, _)) = left else {
        return;
    };
    let model = model.unwrap_or_else(|| m2_assets::name_hash(left.model_name()));
    // Its template: the pickup with its model (the lowest id of several).
    let template = templates
        .leavings
        .pickups
        .iter()
        .filter(|(id, _)| {
            templates
                .by_id(**id)
                .is_some_and(|(_, t)| t.model == Some(model))
        })
        .min_by_key(|(id, _)| **id);
    let (sin, cos) = player.facing.sin_cos();
    let right = Vec3::new(-cos, 0.0, sin);
    flights.leave(crate::flights::Pickup {
        from: 0,
        what: crate::flights::Leaves {
            template: template.map_or(0, |(id, _)| *id),
            model: Some(model),
            reach: template.map_or(1.0, |(_, info)| info.radius),
            weapon: Some(left),
            gun,
            gives: Some((left, kept)),
            icon: template.and_then(|(id, info)| crate::mission::marker_icon(templates, *id, info)),
            icon_flat: template.is_some_and(|(_, info)| info.marker_flat()),
            ..crate::flights::Leaves::default()
        },
        at: player.character.position + right * LEFT_BESIDE,
        yaw: player.facing,
    });
}

/// For checks: the distances driven with goods aboard at which how many
/// are still aboard is logged, metres.
const CARGO_MARKS: [f32; 6] = [100.0, 250.0, 500.0, 1000.0, 2000.0, 3000.0];

/// What [`Game`]'s `cargo_drive` keeps: the vehicle she drives, the goods
/// aboard when she sat in, metres driven, where it was, the next mark.
type CargoDrive = (usize, usize, f32, Vec3, usize);

/// One frame of the goods-aboard count for checks: `driving` is the
/// vehicle she drives, `place` where it is, `riding` the goods
/// ([`Props::cargo_riding_now`]: entity, vehicle, centre, aboard).
/// Arms once she drives a vehicle with goods aboard; at each mark of
/// [`CARGO_MARKS`] driven, a line saying how many are still aboard.
///
/// [`Props::cargo_riding_now`]: crate::props::Props::cargo_riding_now
fn cargo_drive_marks(
    state: Option<CargoDrive>,
    driving: Option<usize>,
    place: Option<Vec3>,
    riding: &[(u32, usize, Vec3, bool)],
    label: impl Fn(usize) -> String,
) -> (Option<CargoDrive>, Vec<String>) {
    let mut lines = Vec::new();
    let aboard = |i: usize| riding.iter().filter(|r| r.1 == i && r.3).count();
    let next = match (driving, place, state) {
        (Some(i), Some(at), Some((v, n, d, last, mark))) if v == i => {
            // A teleport or a reset is not driving.
            let d = d + at.distance(last).min(50.0);
            let mut mark = mark;
            while CARGO_MARKS.get(mark).is_some_and(|&m| d >= m) {
                let on = aboard(i);
                let (label, m) = (label(i), CARGO_MARKS[mark]);
                lines.push(if on >= n {
                    format!(
                        "cargo: all {n} goods still aboard the {label} after {m:.0} m of driving"
                    )
                } else {
                    format!("cargo: {on} of {n} goods aboard the {label} after {m:.0} m of driving")
                });
                mark += 1;
            }
            Some((v, n, d, at, mark))
        }
        (Some(i), Some(at), _) => {
            let n = aboard(i);
            (n > 0).then_some((i, n, 0.0, at, 0))
        }
        _ => None,
    };
    (next, lines)
}

/// Parking: the first spot looked at is this far ahead of her; spots are
/// tried on a grid this fine, out to this far.
const PARK_AHEAD: f32 = 14.0;
const PARK_GRID: f32 = 4.0;
const PARK_SPOTS: i32 = 12;
/// Looks before parking gives up on the vehicles left (cramped ground: a
/// ledge, a town).
const PARK_TRIES: u32 = 40;
/// A spot will do when the ground under the wheels slopes less than this
/// (radians, about 10°; later looks take up to twice it), nothing under
/// the hull rises more than this above them (metres: a rock, a ledge),
/// and it is near the height of her feet (not a roof or a boulder's top):
/// within [`PARK_RISE`] metres, and [`PARK_GRADE`] more for each metre
/// away, up to [`PARK_ROOF`].
const PARK_SLOPE: f32 = 0.18;
const PARK_BUMPS: f32 = 0.3;
const PARK_RISE: f32 = 1.5;
const PARK_GRADE: f32 = 0.15;
const PARK_ROOF: f32 = 8.0;
/// The ground under a spot is looked for from this far above her feet.
const PARK_LOOK: f32 = 60.0;
/// A spot whose middle is less than this above the sea is in it, metres;
/// one whose middle is further than this beyond the rise allowed (see
/// [`PARK_RISE`]) isn't looked at more closely.
const PARK_SHORE: f32 = 0.5;
const PARK_SLACK: f32 = 2.0;
/// Vehicles are let go this far above where they rest, to settle onto
/// their wheels, metres (those not placed as authored: invented).
const DROP: f32 = 0.3;
/// A vehicle placed as authored waits for something under its origin
/// within this many metres (its deck, bridge or ground), metres.
/// Invented: the survey's vehicles stand within 0.2 m of what is under
/// them, bar those on what loads later.
pub const AUTHORED_FLOOR: f32 = 1.5;
/// One with nothing that near under it is put there all the same
/// ([`Put::Raised`]) once she has been within this many metres of it
/// (flat), with nothing near her still loading, for this many seconds: no
/// deck is coming. Both invented, as the wait itself is.
pub(crate) const RAISED_NEAR: f32 = 100.0;
pub(crate) const RAISED_AFTER: f64 = 1.0;
/// But only over ground no further than this under its origin, metres
/// (invented: a little over the 5 m of the one contract target known to
/// need it; one higher up more likely lacks what it stands on).
const RAISED_OVER: f32 = 6.0;
/// Room left between parked vehicles, metres.
const PARK_GAP: f32 = 1.5;

/// Whether a vehicle resting at `at`, turned by `turn`, keeps clear of
/// the placed objects and buildings about (not the ground): its hull's
/// box, from [`PARK_BUMPS`] over the bottom of its bounds up. Invented,
/// as parking is: a semi parked with its hull against a rock was shoved
/// off it as it settled, a different way each run, and its drive then
/// went 2.7 m into the rock in one run of three (#1312's `drive` check).
fn hull_clear(physics: &Physics, (lo, hi): (Vec3, Vec3), at: Vec3, turn: Quat) -> bool {
    let lo = Vec3::new(lo.x, lo.y + PARK_BUMPS, lo.z);
    let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let p = at + turn * corner;
        min = min.min(p);
        max = max.max(p);
    }
    physics.box_clear(min, max, |k| !matches!(k, StaticKey::Cell(_)))
}

/// Parks vehicles that have loaded but have no body yet on flat, clear
/// ground near the spot ahead of the player, facing the way she faces.
fn park(physics: &mut Physics, vehicles: &mut [ParkedVehicle], player: &Player, tries: u32) {
    if !vehicles.iter().any(parkable) {
        return;
    }
    let (s, c) = player.facing.sin_cos();
    let forward = Vec3::new(s, 0.0, c);
    let right = Vec3::new(c, 0.0, -s);
    let feet = player.character.position;
    let ahead = feet + forward * PARK_AHEAD;
    // Spots nearest the one ahead first.
    // Later looks reach further and take steeper ground.
    let reach = PARK_SPOTS + (tries / 2) as i32;
    let steep = PARK_SLOPE * (1.0 + tries as f32 / 8.0).min(2.0);
    let mut spots: Vec<Vec3> = (-reach..=reach)
        .flat_map(|i| (-reach..=reach).map(move |j| (i, j)))
        .map(|(i, j)| ahead + right * (i as f32 * PARK_GRID) + forward * (j as f32 * PARK_GRID))
        .filter(|p| p.distance(feet) > 6.0)
        .collect();
    spots.sort_by(|a, b| a.distance(ahead).total_cmp(&b.distance(ahead)));
    // Footprints taken: centre and radius.
    let mut taken: Vec<(Vec3, f32)> = vehicles
        .iter()
        .filter_map(|v| {
            let at = physics.vehicle_transform(v.id?)?;
            let (lo, hi) = v.spec.bounds;
            Some((
                at.transform_point3((lo + hi) * 0.5),
                footprint_radius(&v.spec),
            ))
        })
        .collect();
    // The ground under each spot's middle, looked at once a look: a spot
    // in the sea, or far above or below her, is passed over before the
    // ground under each vehicle's wheels there is (a look on a coast or a
    // hillside otherwise casts a ray or two dozen for every spot).
    let mut middles: Vec<Option<Option<f32>>> = vec![None; spots.len()];
    for v in vehicles.iter_mut().filter(|v| parkable(v)) {
        let (lo, hi) = v.spec.bounds;
        let radius = footprint_radius(&v.spec);
        let middle = Vec3::new((lo.x + hi.x) * 0.5, 0.0, (lo.z + hi.z) * 0.5);
        // From high above, so a boulder or a cliff taller than her isn't
        // missed by a ray starting inside it (the spot is then too high).
        let ground = |p: Vec3| {
            let top = Vec3::new(p.x, feet.y + PARK_LOOK, p.z);
            physics
                .cast_ray(top, -Vec3::Y, PARK_LOOK + PARK_ROOF * 2.0)
                .map(|(d, _)| top.y - d)
        };
        let spot = spots.iter().zip(&mut middles).find_map(|(&centre, under)| {
            if taken
                .iter()
                .any(|&(c, r)| (c - centre).with_y(0.0).length() < r + radius + PARK_GAP)
            {
                return None;
            }
            let away = (centre - feet).with_y(0.0).length();
            let rise = (PARK_RISE + PARK_GRADE * away).min(PARK_ROOF);
            let h = (*under.get_or_insert_with(|| ground(centre)))?;
            if h < WATERLINE + PARK_SHORE || (h - feet.y).abs() > rise + PARK_SLACK {
                return None;
            }
            // Tilted to the ground under its wheels, clear of what is
            // under its hull.
            let origin = centre - (right * middle.x + forward * middle.z);
            let rest = v.spec.rest_on(origin, player.facing, ground)?;
            (rest.slope <= steep
                && rest.bumps <= PARK_BUMPS
                && (rest.position.y - feet.y).abs() < rise
                && hull_clear(physics, v.spec.bounds, rest.position, rest.rotation))
            .then_some((centre, rest))
        });
        // Nowhere yet (the ground may still be loading): try next tick.
        let Some((centre, rest)) = spot else { continue };
        let at = rest.position + Vec3::Y * DROP;
        v.id = Some(physics.add_vehicle_turned(&v.spec, at, rest.rotation));
        eprintln!("park: the {} is put down ahead of her", v.spec.label);
        taken.push((centre, radius));
    }
}

/// What the fight's rounds, blows and blasts of the last step
/// ([`Combat::struck`], [`Combat::went_off`]) do to the world: blasts
/// knock loose what comes loose and wear down what they reach
/// ([`Destruction::blast`]); supply crates, delivered and placed, break
/// open (a puff of dust off their boards).
/// Cuts the decals the 360's decal manager would hold this frame
/// ([`m2_engine::decals`]): the marks of the rounds that struck fixed
/// objects ([`mark`]), and the `WindowSpawner` decal of each spawner
/// started with its record's word 104 set
/// ([`m2_engine::decals::window_decal`]; queued by the people as
/// [`crate::npc::People::window_decals`]), unless its owner takes no
/// decals (`DisableDecals`). That one's surface normal is the nearest
/// gathered triangle's facing (inferred). A blast's own decal is not made.
fn make_decals(world: &World, props: &Props, combat: &mut Combat) {
    use m2_engine::decals::{self, Decal};
    let templates = &world.index.template_db;
    let made = combat.decals.made;
    combat.decals.keep_on(&world.physics, |key| match key {
        StaticKey::Object(i) => Some(StaticKey::Entity(crate::destruct::key(i))),
        _ => None,
    });
    for s in &combat.struck {
        mark(world, props, &mut combat.decals, s);
    }
    let kind = decals::kind_of(decals::ODD_KIND);
    for (place, rotation, owner) in std::mem::take(&mut combat.window_decals) {
        if props
            .get(owner)
            .is_some_and(|(p, _)| templates.no_decals.contains(&p.template))
        {
            combat.decals.refused += 1;
            continue;
        }
        if !combat.decals.may(kind) {
            continue;
        }
        let (at, along) = decals::window_decal(place, rotation);
        let found = world.physics.static_triangles(
            at - Vec3::splat(kind.depth),
            at + Vec3::splat(kind.depth),
            decals::PER_PART,
        );
        let normal = nearest_facing(&found, at).unwrap_or(-along);
        let Some(texture) = decal_texture(world, at, normal, decals::ODD_KIND) else {
            continue;
        };
        let tris: Vec<[Vec3; 3]> = found.into_iter().map(|t| t.1).collect();
        let size = kind.depth * 2.0;
        let vertices = decals::cut(&tris, at, normal, size, size);
        combat.decals.keep(
            kind,
            Decal {
                on: None,
                texture,
                vertices,
                strength: 1.0,
                fade: None,
            },
        );
    }
    let now = combat.decals.made;
    if now > made && (now.is_power_of_two() || now.is_multiple_of(100)) {
        eprintln!(
            "decals: {now} cut, {} refused; {} small and {} large kept",
            combat.decals.refused,
            combat.decals.small.len(),
            combat.decals.large.len()
        );
    }
}

/// The mark round `s` leaves on the fixed object it struck, if any.
///
/// From the 360 code (`Projectile_HitTest` 0x82296940 into `Decal_Project`
/// 0x821E59A8, in this order): none of a round that has met the water,
/// which doesn't ask for one; none on an object that takes no decals, or
/// none of this round's `DamageKey`; then none once the frame has had its
/// two small ones, a hit that goes on to leave no mark counting as well;
/// none on the terrain; then one for each surface met near the hit, its
/// texture by that surface and the round's key, in the table for a hit
/// that harms what it struck or the one for a hit that does not.
/// Without the tables (not loaded, not the original's case) none.
fn mark(
    world: &World,
    props: &Props,
    decals: &mut m2_engine::decals::Decals,
    s: &crate::combat::Strike,
) {
    use m2_engine::decals::{self, Decal};
    let (Some(key), Some(along)) = (s.key, s.flew) else {
        return;
    };
    // What it struck lies under the water's surface: it met that first.
    if (world.physics.water_at(s.at.x, s.at.z)).is_some_and(|w| s.at.y < w) {
        return;
    }
    let db = &world.index.template_db;
    let template = match key {
        StaticKey::Object(i) | StaticKey::Member(i, _) => {
            world.index.objects.get(i).map(|o| o.template)
        }
        StaticKey::Entity(e) => props.template_of(e),
        StaticKey::Cell(_) => None,
    };
    if template.is_some_and(|t| db.no_decals.contains(&t) || db.undecaled.contains(&(t, s.kind))) {
        decals.refused += 1;
        return;
    }
    let kind = decals::kind_of(s.kind);
    if !decals.may(kind) || matches!(key, StaticKey::Cell(_)) {
        return;
    }
    let Some(body) = world.physics.static_body(key) else {
        return;
    };
    let harms = template.is_some_and(|t| Destruction::harms(world, props, (key, t), s.kind, s.at));
    let found = world
        .physics
        .triangles_of(key, s.at, kind.reach, decals::PER_PART);
    for (surface, vertices) in decals::cut_marks(&found, s.at, along, kind) {
        let keys = *decals::keys_for(harms, &&db.decal_keys, &&db.harmless_decal_keys);
        let (Some(keys), Some(table)) = (keys, &db.decal_table) else {
            return;
        };
        let Some(texture) = decals::texture_for(keys, table, surface, s.kind) else {
            continue;
        };
        decals.keep(
            kind,
            Decal {
                on: Some((key, body)),
                texture,
                vertices,
                strength: 1.0,
                fade: None,
            },
        );
    }
}

/// The texture of the decal a `damage` hit at `at` on a surface facing
/// `normal` leaves: the struck triangle's surface word by the damage key
/// in the decal keys, through the decal table
/// ([`m2_engine::decals::texture_for`]); `None` where the table gives no
/// decal. Without the tables (not loaded), the game's generic marks.
fn decal_texture(world: &World, at: Vec3, normal: Vec3, damage: u32) -> Option<u32> {
    let db = &world.index.template_db;
    let (Some(keys), Some(table)) = (&db.decal_keys, &db.decal_table) else {
        let large = m2_engine::decals::kind_of(damage).large;
        return Some(if large {
            crate::decal_draw::LARGE_TEXTURE
        } else {
            crate::decal_draw::SMALL_TEXTURE
        });
    };
    let surface = world
        .physics
        .cast_ray_surface(at + normal * 0.3, -normal, 0.6)
        .map_or(0, |h| h.3);
    m2_engine::decals::texture_for(keys, table, surface, damage)
}

/// The facing of the gathered triangle nearest `at` (its plane's
/// distance, `at` within its edges first).
fn nearest_facing(found: &[(StaticKey, [Vec3; 3])], at: Vec3) -> Option<Vec3> {
    found
        .iter()
        .filter_map(|(_, t)| {
            let n = (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()?;
            let d = (at - t[0]).dot(n).abs();
            let p = at - n * (at - t[0]).dot(n);
            let inside = (0..3).all(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                (b - a).cross(p - a).dot(n) >= -1e-4
            });
            Some((n, d + if inside { 0.0 } else { 1000.0 }))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| n)
}

fn hit_world(
    world: &mut World,
    props: &mut Props,
    flights: &mut crate::flights::Flights,
    install: Option<&Install>,
    placed: &mut crate::placed::Placed,
    destruction: &mut Destruction,
    combat: &mut Combat,
) {
    make_decals(world, props, combat);
    // Rounds, blows and blasts wear down what they reach, each as the
    // damage table's row for it says (a café chair breaks to a clip; a
    // box or a wall takes nothing of a round); what still stands and
    // comes loose is knocked loose after. A round does nothing to what
    // has no row.
    for s in &combat.struck {
        if let Some(key) = s.key {
            destruction.wear(world, props, install, key, (s.round, s.kind, 0.0), s.at);
        }
    }
    let mut pushes = Vec::new();
    let went_off: Vec<_> = combat
        .went_off
        .iter()
        .enumerate()
        .map(|(i, &at)| (at, combat.went_off_as.get(i).copied().flatten()))
        .collect();
    for (at, of) in went_off {
        let db = &world.index.template_db;
        let Some(blasts) = went_off_blasts(db, at, of) else {
            continue;
        };
        if let Some(line) = own_column_line(db, of, &blasts) {
            eprintln!("{line}");
        }
        combat.last_push = blasts.first().map(|b| b.push);
        pushes.extend(combat.last_push);
        destruction.others_strike = combat.others_went_off.contains(&at);
        for blast in blasts {
            destruction.blast(world, props, install, blast);
        }
        destruction.others_strike = false;
    }
    for push in &pushes {
        let thrown = blast_loose(world, props, &[*push], false);
        let others = combat.others_went_off.contains(&push.at);
        combat.threw(thrown, others);
    }
    blast_pickups(world, flights, &pushes);
    // What was worn down and blows up goes off at once, with the blast
    // its template leaves, and shows what its model's `CollapseState`
    // starts.
    for (at, template, shows, hers) in destruction.set_off.drain(..) {
        let blast = combat::left_blast(&world.index.template_db, template);
        combat.set_off_after(at, 0.0, blast, hers);
        combat.state_shows_of(None, shows, !hers);
    }
    let mut broken = flights.strike(&mut world.physics, &combat.struck, &combat.went_off);
    // The state layers' crates too ([`crate::placed`]).
    broken.extend(placed.strike(
        props,
        &mut world.physics,
        flights,
        &world.index.template_db,
        &combat.struck,
        &combat.went_off,
    ));
    for (guid, at) in broken {
        eprintln!("crate: {guid:#x} breaks open at {at:.1}");
        combat.show(
            Effect::Smoke {
                at: at + Vec3::Y * 0.6,
                size: 1.4,
            },
            1.2,
        );
        combat.show_fx(crate::combat::fx::CRATE, at + Vec3::Y * 0.6);
    }
}

impl Game {
    /// What `struck` and `went_off` do to the world, as the fight's own
    /// rounds and blasts would ([`hit_world`]): the props check's hits
    /// ([`crate::breakables::check`]). The fight's own of the last step
    /// are dropped.
    pub fn hit_world_with(&mut self, struck: Vec<combat::Strike>, went_off: Vec<Vec3>) {
        let scene = &mut self.scene;
        let Some(world) = &mut scene.world else {
            return;
        };
        self.combat.struck = struck;
        self.combat.went_off = went_off;
        self.combat.went_off_as.clear();
        hit_world(
            world,
            &mut scene.props,
            &mut scene.flights,
            scene.install.as_ref(),
            &mut self.placed,
            &mut self.destruction,
            &mut self.combat,
        );
        self.combat.struck.clear();
        self.combat.went_off.clear();
        self.combat.went_off_as.clear();
    }

    /// The vehicles in play as a winch's cargo ([`crate::winches::Cargo`]):
    /// each one's `ConnectPoint`s with their nodes' places on its model.
    /// A delivery's vehicles on its helicopter's cable: each one not yet on
    /// it is made a body where it hangs and hooked once the cable is out
    /// (taken off again if the hook fails, to try the next frame); the
    /// winches whose pilot let go let go of theirs; and where the cabled
    /// ones hang is read back for the flights.
    ///
    /// From the 360 code, as [`crate::winches`] has the winch: the cargo
    /// hooks at its `ConnectPoint` nearest the hook (0x82195C30, only with
    /// the cable out), and letting go (0x82195FF8) leaves it a free body.
    /// The let-go comes when the delivery's pilot lets go over the drop
    /// point ([`m2_engine::heli_pilot::HeliPilot::deliver`]); that the
    /// delivery task's let-go message reaches the winch this way is
    /// inferred.
    fn hang_deliveries_on_cables(&mut self) {
        let Some(world) = self.scene.world.as_mut() else {
            return;
        };
        for body in self.scene.flights.take_detaches() {
            self.winches.detach(&mut world.physics, body);
            eprintln!("winch: the delivery's {body:?} lets its cargo go");
        }
        let lengths: std::collections::HashMap<_, _> = self
            .scene
            .flights
            .winch_bodies()
            .into_iter()
            .filter_map(|(id, _, _)| Some((id, self.winches.length(id)?)))
            .collect();
        self.scene.flights.winch_lengths = lengths;
        self.pickups_hook_on();
        let bodies: Vec<m2_engine::VehicleId> = self
            .scene
            .flights
            .winch_bodies()
            .into_iter()
            .map(|(id, _, _)| id)
            .filter(|&id| self.winches.state(id) == Some(m2_engine::winch::WinchState::Deployed))
            .collect();
        for &heli in &bodies {
            for (guid, at, turn) in self.scene.flights.uncabled(heli, &self.scene.vehicles) {
                let Some(i) = self
                    .scene
                    .vehicles
                    .iter()
                    .position(|v| v.guid == Some(guid) && v.id.is_none())
                else {
                    continue;
                };
                let Some(world) = self.scene.world.as_mut() else {
                    return;
                };
                let id = world
                    .physics
                    .add_vehicle_turned(&self.scene.vehicles[i].spec, at, turn);
                self.scene.vehicles[i].id = Some(id);
                let load = crate::winches::Load::Vehicle(id);
                let cargo = self.winch_cargo().into_iter().find(|c| c.id == load);
                let Some(world) = self.scene.world.as_mut() else {
                    return;
                };
                let hooked =
                    cargo.is_some_and(|c| self.winches.attach_under(&mut world.physics, heli, &c));
                if hooked {
                    eprintln!("winch: the delivery's {guid:#x} hangs on its cable at {at:.1}");
                    self.scene.flights.cabled(guid, id);
                } else {
                    world.physics.remove_vehicle(id);
                    self.scene.vehicles[i].id = None;
                }
            }
        }
        // Crates too (0x82195C30 hooks any object with a physics body): each
        // a loose body of its own, hooked by the middle of its top.
        for heli in bodies {
            for c in self.scene.flights.uncabled_crates(heli) {
                let Some(world) = self.scene.world.as_mut() else {
                    return;
                };
                let id = world.physics.add_prop_body(&c.piece, c.place, false);
                if self
                    .winches
                    .attach_body(&mut world.physics, heli, id, c.hook)
                {
                    eprintln!(
                        "winch: the delivery's crate {:#x} hangs on its cable at {:.1}, {:.0} kg",
                        c.guid,
                        c.place.w_axis.truncate(),
                        c.piece.mass
                    );
                    self.scene.flights.crate_cabled(c.guid, id);
                } else {
                    world.physics.remove_debris(id);
                }
            }
        }
        if let Some(world) = self.scene.world.as_ref() {
            self.scene.flights.set_cable_places(&world.physics);
        }
        for line in self.scene.flights.mind_winches(&self.winches) {
            eprintln!("{line}");
        }
    }

    /// The helicopters sent to pick something up (the scripts' `Pickup`
    /// goal): where each one's hook hangs is told to its pilot, and what
    /// it came for is hooked once its magnet would take it (0x82197710).
    /// Standing, it was fixed in the world; hooked, it is a loose body.
    fn pickups_hook_on(&mut self) {
        let Some(world) = self.scene.world.as_mut() else {
            return;
        };
        let flights = &mut self.scene.flights;
        flights.hooks = (flights.winch_bodies().into_iter())
            .filter_map(|(id, _, _)| Some((id, self.winches.hook(&world.physics, id)?)))
            .collect();
        for r in flights.reaching() {
            let top = r.place.transform_point3(r.hook);
            if !self.winches.magnet_takes(&world.physics, r.body, top) {
                continue;
            }
            let id = world.physics.add_prop_body(&r.piece, r.place, false);
            if self
                .winches
                .attach_body(&mut world.physics, r.body, id, r.hook)
            {
                self.scene.props.hide(&mut world.physics, [r.guid]);
                flights.took(r.body, r.guid, id);
                eprintln!(
                    "pickup: the magnet takes {:#x} at {top:.1}, {:.0} kg",
                    r.guid, r.piece.mass
                );
            } else {
                world.physics.remove_debris(id);
            }
        }
    }

    /// The props near the hooks whose magnets look now, with their
    /// `ConnectPoint`s' nodes: but for what a flight was sent to pick up,
    /// which it hooks itself ([`pickups_hook_on`](Self::pickups_hook_on)).
    fn winch_props(&mut self) -> Vec<crate::winches::Cargo> {
        let (Some(source), Some(world)) = (self.scene.source.as_mut(), self.scene.world.as_mut())
        else {
            return Vec::new();
        };
        let sought = self.scene.flights.sought();
        let searches = self.winches.searches(&world.physics);
        for &(at, reach) in &searches {
            (self.scene.props).free_whole(&mut world.physics, at, reach, &sought);
        }
        let db = &world.index.template_db;
        let mut near: Vec<crate::props::LoadNear> = (searches.iter())
            .flat_map(|&(at, reach)| self.scene.props.loads_near(&world.physics, at, reach))
            .filter(|l| !sought.contains(&l.entity))
            .collect();
        near.sort_unstable_by_key(|l| l.entity);
        near.dedup_by_key(|l| l.entity);
        near.into_iter()
            .map(|l| {
                let name = db.names.get(&l.template).map_or("", String::as_str);
                let points = db.connect_points_for(name, l.model);
                let nodes = if points.is_empty() {
                    &[][..]
                } else {
                    self.winches
                        .nodes(l.model, || crate::hijack::nodes(source, l.model))
                };
                let at = |bone| {
                    let (_, at) = nodes.iter().find(|(n, _)| *n == bone)?;
                    Some(l.from_model.transform_point3(*at))
                };
                crate::winches::Cargo {
                    id: crate::winches::Load::Prop(l.entity, l.body),
                    points: points.iter().map(|&p| (p, at(p.bone))).collect(),
                    carriable: true,
                }
            })
            .collect()
    }

    /// The vehicles in play as a winch might take them.
    pub fn winch_cargo(&mut self) -> Vec<crate::winches::Cargo> {
        let (Some(source), Some(world)) = (self.scene.source.as_mut(), self.scene.world.as_ref())
        else {
            return Vec::new();
        };
        let db = &world.index.template_db;
        self.scene
            .vehicles
            .iter()
            .filter_map(|v| {
                let id = v.id?;
                let points = db.connect_points_for(&v.spec.label, v.spec.model);
                let nodes = if points.is_empty() {
                    &[][..]
                } else {
                    self.winches
                        .nodes(v.spec.model, || crate::hijack::nodes(source, v.spec.model))
                };
                Some(crate::winches::Cargo {
                    id: crate::winches::Load::Vehicle(id),
                    points: points
                        .iter()
                        .map(|&p| {
                            let at = nodes.iter().find(|(n, _)| *n == p.bone).map(|(_, a)| *a);
                            (p, at)
                        })
                        .collect(),
                    carriable: v.spec.kind != m2_engine::vehicle::HELICOPTER,
                })
            })
            .collect()
    }

    /// The load bed of vehicle model `model` (its `HP_Truckbed` node),
    /// once looked up.
    pub fn bed(&self, model: u32) -> Option<Vec3> {
        self.beds.get(&model).copied().flatten()
    }

    /// What a vehicle like `crasher` going at its velocity does to what
    /// its box meets, as one driven would ([`run_into`]): the props
    /// check's crashes ([`crate::breakables::check`]).
    pub fn crash_with(&mut self, crasher: &Crasher) {
        let scene = &mut self.scene;
        let Some(world) = &mut scene.world else {
            return;
        };
        let touched = world
            .physics
            .statics_in_box(crasher.place, crasher.bounds)
            .into_iter()
            .map(|key| crate::destruct::Touch {
                key,
                at: None,
                closing: crasher.velocity.length(),
            })
            .collect();
        run_into(
            world,
            &mut scene.props,
            &mut self.destruction,
            scene.install.as_ref(),
            crasher,
            touched,
            (crasher.velocity.length(), "props check's vehicle", None),
            |_, _, _, _| {},
        );
    }
}

/// A vehicle that may carry what stands on it: its index among the
/// scene's and its physics id, and its load bed in its space.
type Carrier = ((usize, m2_engine::VehicleId), Vec3);

/// A vehicle model's own collision, which its load bed's goods lie on.
type BedShape = Option<std::sync::Arc<m2_engine::CollisionShape>>;

/// How many frames after goods are loaded `cargo-wake:` lines are
/// logged (log only).
const CARGO_WAKE_LOG: u32 = 90;

/// The node of a vehicle model that is its load bed (the scripts count
/// the goods on it there: PirCon002's `GetHardpointPosition(truck,
/// "HP_Truckbed")`).
pub(crate) const BED_NODE: &str = "HP_Truckbed";

/// What goods on vehicle model `model` lie on: its solid pieces, or, without
/// those, all its `PHY2` shapes as a hollow mesh (model space):
/// a pickup's bed floor and sides, for the goods on it to lie on.
fn bed_shape(
    source: &mut m2_engine::AssetSource<std::io::BufReader<std::fs::File>>,
    model: u32,
) -> Option<std::sync::Arc<m2_engine::CollisionShape>> {
    let data = source.model(model).ok()?;
    let solid = (data.parse().ok()).and_then(|m| m2_engine::vehicle::load_bed(&m, &data.base));
    let bed = match solid {
        Some(bed) => bed,
        None => m2_engine::CpuModel::from_data(&data, 0).ok()?.collision?,
    };
    Some(std::sync::Arc::new(bed))
}

/// The props within this of a scripts' vehicle's load bed are logged
/// once, metres.
const TOLD_REACH: f32 = 6.0;

/// Props up to this far under the bed node, or this far over it
/// (metres), count as on it, over the vehicle's footprint (invented:
/// PirCon002's rum jugs stand 0.1 m above its wheels' bottom, about
/// 1.5 m under the node, when the truck is put down).
const BED_UNDER: f32 = 2.0;
const BED_OVER: f32 = 1.0;

/// Whether prop `entity` stands on `vehicle`'s load bed, whose node is at
/// `bed` in its space: over its footprint, from [`BED_UNDER`] under the
/// node's height to [`BED_OVER`] over it.
fn on_bed(props: &Props, vehicle: &Crasher, bed: Vec3, entity: u32) -> bool {
    props
        .centre(entity)
        .is_some_and(|c| within_bed(vehicle.place, vehicle.bounds, bed, c))
}

/// Whether point `c` is over the footprint `(lo, hi)` of a vehicle placed
/// at `place`, from [`BED_UNDER`] under its bed node `bed` (its space) to
/// [`BED_OVER`] over it.
fn within_bed(place: Mat4, (lo, hi): (Vec3, Vec3), bed: Vec3, c: Vec3) -> bool {
    let l = place.inverse().transform_point3(c);
    l.x > lo.x
        && l.x < hi.x
        && l.z > lo.z
        && l.z < hi.z
        && l.y > bed.y - BED_UNDER
        && l.y < bed.y + BED_OVER
}

/// Frames the bed test is logged after she gets into or out of a vehicle.
const CARGO_SEAT_LOG: u32 = 10;

/// Log only: what [`within_bed`] sees for point `c` on a vehicle placed at
/// `place` (none: no body, so the test passes it): the vehicle's place, the
/// point in its space against the footprint and the height limits, and
/// which limits it is outside.
fn bed_test_report(
    place: Option<Mat4>,
    (lo, hi): (Vec3, Vec3),
    bed: Option<Vec3>,
    c: Vec3,
) -> String {
    let (Some(place), Some(bed)) = (place, bed) else {
        return format!("no body or no bed node (passes): point {c:.2}");
    };
    let l = place.inverse().transform_point3(c);
    let (under, over) = (bed.y - BED_UNDER, bed.y + BED_OVER);
    let mut out = Vec::new();
    if l.x <= lo.x || l.x >= hi.x {
        out.push("x");
    }
    if l.z <= lo.z || l.z >= hi.z {
        out.push("z");
    }
    if l.y <= under {
        out.push("under");
    }
    if l.y >= over {
        out.push("over");
    }
    format!(
        "vehicle at {:.2}, local {l:.2} in x {:.2}..{:.2}, z {:.2}..{:.2}, y {under:.2}..{over:.2}: {}",
        place.w_axis.truncate(),
        lo.x,
        hi.x,
        lo.z,
        hi.z,
        if out.is_empty() {
            "on the bed".to_owned()
        } else {
            format!("outside {}", out.join(", "))
        }
    )
}

/// Vehicles knock loose what they hit that comes loose, with the weight
/// and speed for it ([`KNOCK_RATIO`]): it flies off ahead, and the vehicle
/// ploughs on slowed as by the mass it shifted, rather than stopped as by
/// a wall (the step just taken stopped it). First they break what they
/// run into that their weight breaks ([`Destruction::crash`]: plants,
/// bushes, fences, lampposts, the island's and the state layers'), going
/// on through it.
/// Her `SoundKey`: her hero template's (`SoundMaterial (hum_hero_mattias)`
/// on Mattias), 0 for none.
fn her_sound_key(db: &m2_engine::Templates, hero: &str) -> u32 {
    db.id(hero)
        .and_then(|t| db.sound_keys.get(&t).copied())
        .unwrap_or(0)
}

/// A round's `SoundKey`: its template's, else (a gun's template) the
/// ammunition the gun fires's.
fn round_sound_key(db: &m2_engine::Templates, round: u32) -> u32 {
    db.sound_keys
        .get(&round)
        .or_else(|| {
            db.leavings
                .ammo
                .get(&round)
                .and_then(|a| db.sound_keys.get(a))
        })
        .copied()
        .unwrap_or(0)
}

/// The `SoundKey` of what was struck (0 for none known): a person's or
/// vehicle's template's, a placed object's or prop's, the ground's
/// surface word.
fn struck_sound_key(
    index: &m2_engine::WorldIndex,
    props: &Props,
    vehicles: &[ParkedVehicle],
    people: &crate::npc::People,
    hero: &str,
    struck: combat::Struck,
) -> u32 {
    let db = &index.template_db;
    let template_key = |t: Option<u32>| t.and_then(|t| db.sound_keys.get(&t).copied()).unwrap_or(0);
    match struck {
        combat::Struck::Person(j) => people
            .npcs
            .get(j)
            .and_then(|n| people.kinds.get(n.kind))
            .map_or(0, |k| template_key(db.id(&k.role))),
        combat::Struck::Her => her_sound_key(db, hero),
        combat::Struck::Vehicle(i) => vehicles.get(i).map_or(0, |v| {
            vehicle_sound_key(db, &v.spec.label, v.spec.model).unwrap_or(0)
        }),
        combat::Struck::Static(Some(StaticKey::Cell(_)) | None, surface) => surface,
        combat::Struck::Static(Some(StaticKey::Object(i) | StaticKey::Member(i, _)), _) => {
            template_key(index.objects.get(i).map(|o| o.template))
        }
        combat::Struck::Static(Some(StaticKey::Entity(e)), _) => {
            template_key(props.get(e).map(|(p, _)| p.template))
        }
    }
}

/// What `hits`, a tick's rounds striking things ([`combat::Hit`]), are
/// heard as: the three that damage most ([`combat::heard_hits`]), each
/// the sound table's cue ([`m2_engine::tuning::KeyTable::contact_cue`])
/// for what it struck's `SoundKey` and the round's
/// ([`round_sound_key`]: `projectile_bullet_rifle` on the rifles'
/// rounds), damaging when the damage table's cell for the two is over 0,
/// at its full level, where it struck. What it struck: a person, their
/// template's (`hum_soldier`, `hum_civ`); her, her hero template's
/// (`hum_hero_mattias`, `hum_hero_jen`, `hum_hero_chris`); a vehicle, its template's; the
/// ground, the word of the triangle (`TERRAIN_GRASS`); a placed object
/// or prop, its template's. From the 360 code: 0x8235E190 takes the
/// struck side's key and the round's by 0x8235E600, the damage cell by
/// 0x823987D0, and plays 0x8235E798's cue at 1.0 in the hit slots; its
/// fixed override table (0x82398A20, data 0x82DE4A40) is empty, so every
/// hit goes by the sound table. Inferred: a person whose kind names no
/// template looks up as 0 (the table's first row).
pub(crate) fn hit_cues(
    index: &m2_engine::WorldIndex,
    props: &Props,
    vehicles: &[ParkedVehicle],
    people: &crate::npc::People,
    hero: &str,
    hits: Vec<combat::Hit>,
) -> Vec<(Vec3, u32, f32)> {
    let db = &index.template_db;
    let Some(table) = db.sound_table.as_ref() else {
        return Vec::new();
    };
    let modifier = |t: Option<u32>| t.and_then(|t| db.modifiers.get(&t).copied());
    let ranked: Vec<(combat::Hit, f32)> = hits
        .into_iter()
        .map(|h| {
            let cell = h.cell.unwrap_or_else(|| {
                let row = match h.struck {
                    combat::Struck::Static(
                        Some(StaticKey::Object(i) | StaticKey::Member(i, _)),
                        _,
                    ) => modifier(index.objects.get(i).map(|o| o.template)),
                    combat::Struck::Static(Some(StaticKey::Entity(e)), _) => {
                        modifier(props.get(e).map(|(p, _)| p.template))
                    }
                    _ => Some(m2_assets::name_hash(m2_engine::durability::TERRAIN_KEY)),
                };
                let column = if h.kind != 0 {
                    h.kind
                } else {
                    m2_assets::name_hash("Bullet")
                };
                match (db.damage.as_ref(), row) {
                    (Some(t), Some(r)) => t.scale(r, column).unwrap_or(0.0),
                    _ => 0.0,
                }
            });
            (h, cell)
        })
        .collect();
    let mut out = Vec::new();
    for (h, cell) in combat::heard_hits(ranked) {
        let struck = struck_sound_key(index, props, vehicles, people, hero, h.struck);
        let round = round_sound_key(db, h.round);
        match table.contact_cue(struck, round, cell > 0.0) {
            Some(cue) => {
                eprintln!(
                    "hit: {:?} struck by round {:08x}: keys {struck:08x} x {round:08x}, cell {cell:.2} \
                     -> cue {cue:08x}",
                    h.struck, h.round
                );
                out.push((h.at, cue, cell));
            }
            None => eprintln!(
                "hit: {:?} struck by round {:08x}: keys {struck:08x} x {round:08x}: no cue, silent",
                h.struck, h.round
            ),
        }
    }
    out
}

/// What `contacts`, a tick's new meetings of vehicles with each other
/// and the world ([`combat::Contact`]), are heard as: the three of the
/// most mass ([`combat::heard_contacts`]), each the sound table's cue
/// ([`m2_engine::tuning::KeyTable::contact_cue`]) for the vehicle's
/// `SoundKey` and what it met's: another vehicle's; the ground's, the
/// word of the triangle met (its surface, as a round's: `TERRAIN_GRASS`);
/// a placed object's or state layer prop's, its template's. At
/// [`m2_engine::tuning::contact_level`] of its closing speed. Each where
/// it met. From the 360 code: 0x8235E3A8 takes each side's key by
/// 0x8235E600 (0x82399040: its template's sound key component
/// 0x83654A5C, or for the ground, kind 13, the word of the material met,
/// 0x8216F120) and plays 0x8235E798's cue at the event's place; a side
/// with no key looks up as 0 (the table's first row or column).
pub(crate) fn contact_cues(
    index: &m2_engine::WorldIndex,
    physics: &Physics,
    props: &Props,
    vehicles: &[ParkedVehicle],
    contacts: Vec<combat::Contact>,
) -> Vec<(Vec3, u32, f32, bool, f32)> {
    let db = &index.template_db;
    let Some(table) = db.sound_table.as_ref() else {
        return Vec::new();
    };
    let vehicle_key =
        |v: &ParkedVehicle| vehicle_sound_key(db, &v.spec.label, v.spec.model).unwrap_or(0);
    let mut out = Vec::new();
    for c in combat::heard_contacts(contacts) {
        let Some(v) = vehicles.get(c.vehicle) else {
            continue;
        };
        let other = match c.met {
            combat::Met::Vehicle(j) => vehicles.get(j).map_or(0, vehicle_key),
            combat::Met::Static(StaticKey::Cell(_)) => physics
                .cast_ray_surface(c.at - c.normal * 0.5, c.normal, 1.0)
                .map_or(0, |(.., surface)| surface),
            combat::Met::Static(StaticKey::Object(i) | StaticKey::Member(i, _)) => index
                .objects
                .get(i)
                .and_then(|o| db.sound_keys.get(&o.template).copied())
                .unwrap_or(0),
            combat::Met::Static(StaticKey::Entity(e)) => props
                .get(e)
                .and_then(|(p, _)| db.sound_keys.get(&p.template).copied())
                .unwrap_or(0),
        };
        let own = vehicle_key(v);
        let level = m2_engine::tuning::contact_level(c.closing);
        match table.contact_cue(own, other, c.damaging) {
            Some(cue) => {
                eprintln!(
                    "contact: the {} met {:?} at {:.1} m/s: keys {own:08x} x {other:08x}, {} -> \
                     cue {cue:08x} at {level:.2}",
                    v.spec.label,
                    c.met,
                    c.closing,
                    if c.damaging {
                        "damaging"
                    } else {
                        "not damaging"
                    }
                );
                out.push((
                    c.at,
                    cue,
                    level,
                    matches!(c.met, combat::Met::Vehicle(_)),
                    c.mass,
                ));
            }
            None => eprintln!(
                "contact: the {} met {:?}: keys {own:08x} x {other:08x}: no cue, silent",
                v.spec.label, c.met
            ),
        }
    }
    out
}

/// A vehicle's template's `SoundKey`: the template its label names that
/// has one, else the lowest vehicle template of its `model` that has one
/// (a traffic or mission vehicle whose label is no template's name).
pub(crate) fn vehicle_sound_key(db: &m2_engine::Templates, label: &str, model: u32) -> Option<u32> {
    db.ids(label)
        .into_iter()
        .find_map(|t| db.sound_keys.get(&t).copied())
        .or_else(|| {
            let mut by_model: Vec<u32> = db
                .infos
                .iter()
                .filter(|(_, i)| i.model == Some(model) && i.vehicle.is_some())
                .map(|(&t, _)| t)
                .filter(|t| db.sound_keys.contains_key(t))
                .collect();
            by_model.sort_unstable();
            by_model.first().and_then(|t| db.sound_keys.get(t).copied())
        })
}

/// The props standing in the box `bounds` of a vehicle placed at `place`:
/// those with collision there, and those standing round it without.
fn standing_in_box(
    physics: &Physics,
    props: &Props,
    place: Mat4,
    bounds: (Vec3, Vec3),
) -> Vec<u32> {
    let (lo, hi) = bounds;
    let mut near: Vec<u32> = physics
        .statics_in_box(place, bounds)
        .into_iter()
        .filter_map(|k| match k {
            StaticKey::Entity(e) => Some(e),
            _ => None,
        })
        .collect();
    near.extend(props.standing_near(
        place.transform_point3((lo + hi) * 0.5),
        (hi - lo).length() * 0.5,
    ));
    near
}

/// Takes the collision off the goods standing on each scripts' vehicle's
/// load bed ([`Props::hold_on_bed`]) before the physics steps, so a
/// vehicle placed this frame never meets them.
///
/// From Xenia p769a: the El Grande's crates had no body until their first
/// physics, 15 s after the truck slept (hibernating objects have none on
/// the 360, research notes section 26), so the truck settled under them
/// untouched: (-0.20, +0.18, +0.03) m from its authored place. In the
/// alpha the crates' standing collision was taken off only after the
/// physics step ([`knock_loose`]), so the truck's first step met all 20
/// in its bed (OilCon020, #1144's run: 24 contacts, the truck kicked up
/// at 3.4 m/s and spun 0.43 rad/s); it came to rest 14 degrees round
/// from its authored turn, and the two crates authored nearest its right
/// side, loaded where they were authored, hung over it and fell off.
fn hold_goods_on_beds(
    physics: &mut Physics,
    props: &mut Props,
    vehicles: &[ParkedVehicle],
    beds: &[Option<Vec3>],
) {
    for (v, bed) in vehicles.iter().zip(beds) {
        let (Some(id), Some(_), Some(b)) = (v.id, v.guid, bed) else {
            continue;
        };
        let Some(place) = physics.vehicle_transform(id) else {
            continue;
        };
        let standing = Crasher {
            place,
            bounds: v.model.bounds,
            velocity: Vec3::ZERO,
            mass: v.spec.mass,
            sound: 0,
        };
        let mut near = standing_in_box(physics, props, place, v.model.bounds);
        // Goods that came in as bodies of their own too, or its hull's
        // first step throws them out from under itself (issue 1642). Not
        // for a vehicle going, which runs into what is in its way.
        if physics.vehicle_velocity_before(id).length() < KNOCK_SPEED {
            let (lo, hi) = v.model.bounds;
            for e in props.bodies_standing_near(
                physics,
                place.transform_point3((lo + hi) * 0.5),
                (hi - lo).length() * 0.5,
            ) {
                if on_bed(props, &standing, *b, e) && props.unbody_on_bed(physics, e) {
                    near.push(e);
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for e in near {
            if props.is_cargo(e) || !on_bed(props, &standing, *b, e) {
                continue;
            }
            if props.hold_on_bed(physics, e) {
                eprintln!(
                    "cargo: {e:#x} held on the {}'s bed without collision until loaded",
                    v.spec.label
                );
            }
        }
    }
}

/// Seconds after a knock its vehicle's vertical velocity is logged.
const KICK_LOOK: f32 = 0.5;

/// Who a person's bump was ([`person_bumps`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bumper {
    Her,
    Person(usize),
}

/// What people's bumps into loose props do, the collision events their
/// proxies post ([`m2_engine::physics::PersonBump`], 0x82178AD8) on the
/// queue the 360's vehicles' go on (0x821639B8, 0x8320C6F0):
///
/// - **Heard**, every one, damaging or not, as a vehicle's contact is
///   ([`contact_cues`], 0x8235E3A8): the sound table's cue for the
///   person's `SoundKey` and the prop's, at
///   [`m2_engine::tuning::contact_level`] of the closing speed; the three
///   largest a frame ([`m2_engine::tuning::CONTACTS_HEARD`]).
/// - **Damage**, by the crash step (0x8228B5F0): one side a person and no
///   `Crusher`, nothing unless the prop moves at
///   [`m2_engine::run_over::OTHER_SPEED`] or more and closes at
///   [`m2_engine::run_over::PERSON_CLOSING`] or more (so walking into a
///   still prop never hurts either). Past that gate:
///   - the prop takes a hundredth of the size (floor 5) by its row's cell
///     for the people's `DamageKey` ([`Destruction::crash_person`]),
///     unless its body carries the fake-prop property 0x2009 (the event's
///     +0x4D, 0x82155620: a fake prop takes none);
///   - the person takes [`m2_engine::run_over::person_damage`] by their
///     row's cell for the prop's `DamageKey` (0xED057225 where its
///     template names none, 0x82398FC0).
///
/// **Inferred**: the person met is the one standing where the bump's
/// person stood (within 5 cm); the three heard are ranked by the event's
/// size (the 360 ranks a frame's contacts by mass, 0x82361CE8, vehicles'
/// and people's together; here people's are ranked apart).
#[allow(clippy::too_many_arguments)]
fn person_bumps(
    world: &mut World,
    props: &mut Props,
    people: &mut crate::npc::People,
    her: Option<(&str, Vec3)>,
    destruction: &mut Destruction,
    install: Option<&Install>,
    combat: &mut combat::Combat,
    bumps: Vec<m2_engine::physics::PersonBump>,
) {
    use m2_engine::run_over::{OTHER_SPEED, PERSON_CLOSING};
    let mut heard: Vec<(f32, Vec3, u32, f32)> = Vec::new();
    for b in bumps {
        let Some(key) = props
            .body_entity(b.debris)
            .map(StaticKey::Entity)
            .or_else(|| {
                world
                    .as_bodies()
                    .find(|(_, ids)| ids.contains(&b.debris))
                    .map(|(i, _)| StaticKey::Object(i))
            })
        else {
            continue;
        };
        let db = &world.index.template_db;
        let template = match key {
            StaticKey::Entity(e) => props.get(e).map(|(p, _)| p.template),
            StaticKey::Object(i) | StaticKey::Member(i, _) => {
                world.index.objects.get(i).map(|o| o.template)
            }
            StaticKey::Cell(_) => None,
        };
        let near = |at: Vec3| at.distance(b.person) < 0.05;
        let who = match her {
            Some((_, at)) if near(at) => Some(Bumper::Her),
            _ => people
                .npcs
                .iter()
                .position(|n| near(n.character.position))
                .map(Bumper::Person),
        };
        let person_kind = db.person_key;
        let prop_kind = template
            .and_then(|t| db.damage_keys.get(&t).copied())
            .unwrap_or(m2_engine::durability::NO_DAMAGE_KEY);
        let row = template.and_then(|t| db.modifiers.get(&t).copied());
        let damaging = match (db.damage.as_ref(), row) {
            (Some(t), Some(r)) => t.scale(r, person_kind).unwrap_or(0.0) > 0.0,
            _ => false,
        };
        // Heard.
        let theirs = match who {
            Some(Bumper::Her) => her.map_or(0, |(h, _)| her_sound_key(db, h)),
            Some(Bumper::Person(j)) => people
                .npcs
                .get(j)
                .and_then(|n| people.kinds.get(n.kind))
                .and_then(|k| db.id(&k.role))
                .and_then(|t| db.sound_keys.get(&t).copied())
                .unwrap_or(0),
            None => 0,
        };
        let its = template
            .and_then(|t| db.sound_keys.get(&t).copied())
            .unwrap_or(0);
        if let Some(cue) = db
            .sound_table
            .as_ref()
            .and_then(|s| s.contact_cue(theirs, its, damaging))
        {
            heard.push((b.event.size, b.at, cue, b.event.closing));
        }
        // Damage: the crash step's person gate.
        let hard = m2_engine::durability::crash_base(b.event.size) > 0.0
            && b.body_speed >= OTHER_SPEED
            && b.event.closing >= PERSON_CLOSING;
        eprintln!(
            "bump: {who:?} met prop {key:?} closing at {:.1} m/s (it at {:.1}): size {:.1}{}",
            b.event.closing,
            b.body_speed,
            b.event.size,
            if hard { ", hard enough to hurt" } else { "" }
        );
        if !hard {
            continue;
        }
        let fake = template
            .and_then(|t| db.fake_masses.get(&t))
            .is_some_and(|f| f.fake);
        if !fake && let Some(install) = install {
            destruction.crash_person(
                world,
                props,
                install,
                key,
                b.event.size,
                person_kind,
                (b.velocity, b.mass),
            );
        }
        match who {
            Some(Bumper::Her) => combat.bumped_her(b.event, b.body_speed, prop_kind, b.at),
            Some(Bumper::Person(j)) => {
                let others = combat.thrown_by_others(key);
                let event = (b.event, b.body_speed);
                combat.bumped_person(people, j, event, prop_kind, b.at, others);
            }
            None => {}
        }
    }
    heard.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (size, at, cue, closing) in heard.into_iter().take(m2_engine::tuning::CONTACTS_HEARD) {
        // The pool's priority is the two bodies' mass; a bump carries
        // only its crash size (closing x the masses' roots summed x 0.1,
        // [`m2_engine::durability::crash_size`]), so the masses are taken
        // back from it as the square of that sum (inferred).
        let roots = if closing.abs() > 1.0e-3 {
            size * 10.0 / closing.abs()
        } else {
            0.0
        };
        combat.contact(
            at,
            cue,
            m2_engine::tuning::contact_level(closing),
            roots * roots,
            false,
        );
    }
}

/// Returns each vehicle that knocked something loose: its id, label and/// vertical velocity just before (m/s).
fn knock_loose(
    world: &mut World,
    props: &mut Props,
    vehicles: &[ParkedVehicle],
    (beds, told): (&[Option<Vec3>], &mut HashSet<usize>),
    destruction: &mut Destruction,
    install: Option<&Install>,
    hero: Vec3,
) -> (
    Vec<(m2_engine::VehicleId, String, f32)>,
    Vec<combat::LooseMet>,
) {
    let mut knocked = Vec::new();
    let mut met = Vec::new();
    let mut heard = Vec::new();
    // Its parts' times ([`crate::spans`]).
    let zero = std::time::Duration::ZERO;
    let (mut on_beds, mut hits, mut runs) = (zero, zero, zero);
    for (index, (v, bed)) in vehicles
        .iter()
        .zip(beds.iter().chain(std::iter::repeat(&None)))
        .enumerate()
    {
        let Some(id) = v.id else { continue };
        let lap = std::time::Instant::now();
        // The scripts' vehicles with a load bed take up what stands on it
        // as soon as they are placed, standing or not: the scripts count
        // the goods on the bed from then on (PirCon002 counted none, and
        // gave up, while the truck stood with its jugs still the layer's).
        if let (Some(_), Some(b), Some(place)) = (v.guid, bed, world.physics.vehicle_transform(id))
        {
            let standing = Crasher {
                place,
                bounds: v.model.bounds,
                velocity: Vec3::ZERO,
                mass: v.spec.mass,
                sound: 0,
            };
            // What stands in its box with collision, and what has none
            // (PirCon004's organ boxes: none rode, and the truck left
            // them standing where it was parked).
            let (lo, hi) = v.model.bounds;
            let mut near = standing_in_box(&world.physics, props, place, v.model.bounds);
            // And goods that are bodies of their own (they came in before
            // the vehicle was placed): where their bodies lie.
            for e in props.bodies_standing_near(
                &world.physics,
                place.transform_point3((lo + hi) * 0.5),
                (hi - lo).length() * 0.5,
            ) {
                props.follow_body(&world.physics, e);
                near.push(e);
            }
            near.sort_unstable();
            near.dedup();
            // Once the props round it have loaded: what stands round the
            // bed, and how, for the log.
            let bed_at = place.transform_point3(*b);
            if !told.contains(&index) {
                let round = props.told_near(bed_at, TOLD_REACH);
                if !round.is_empty()
                    && (round.iter().all(|t| !t.contains("(not "))
                        || round.iter().any(|t| t.starts_with("0x4")))
                {
                    told.insert(index);
                    eprintln!(
                        "cargo: by the {} (bed at {bed_at:.2}): {}",
                        v.spec.label,
                        round.join("; ")
                    );
                }
            }
            for e in near {
                // A good comes out of hibernation, and gets its bodies, only
                // once she is within 1.2 x its template's `HibernationControl`
                // `Distance` (100 m without one), flat, as every hibernating
                // object does on the 360 (0x8225AE18 / 0x8225B5B8; research
                // notes section 26). Xenia cargo1: the El Grande's crates
                // OilCon020_Carbine_b (Distance 100) got bodies with her 119
                // to 121 m away, the _global_gunboxA ones (65) at 76 to 78 m,
                // the truck (250) at 240 m. The wake's per-frame budget
                // (0x82BD21A4, 1000 and +300) is not ported.
                let distance = props
                    .template_of(e)
                    .and_then(|t| world.index.template_db.hibernation.get(&t).copied())
                    .unwrap_or(m2_engine::population::HIBERNATION_DEFAULT);
                let awake = props.placed(e).is_some_and(|(_, at)| {
                    (at - hero).with_y(0.0).length()
                        <= distance * m2_engine::population::HIBERNATION_WAKE
                });
                // And only once the vehicle under it sleeps: Xenia p769a,
                // the El Grande asleep at 265.6 s, its crates' first
                // physics from 281.3 s (the 360's gate itself is not
                // traced: inferred from that order).
                if props.is_cargo(e) || !on_bed(props, &standing, *b, e) {
                    continue;
                }
                // Until then it has no collision ([`Props::hold_on_bed`]).
                if props.hold_on_bed(&mut world.physics, e) {
                    eprintln!(
                        "cargo: {e:#x} held on the {}'s bed without collision until loaded",
                        v.spec.label
                    );
                }
                if awake
                    && world.physics.vehicle_asleep(id)
                    && props.load(&mut world.physics, e, (index, id))
                {
                    eprintln!("cargo: {e:#x} rides on the {}", v.spec.label);
                }
            }
        }
        let lap = {
            let now = std::time::Instant::now();
            on_beds += now - lap;
            now
        };
        let before = world.physics.vehicle_velocity_before(id);
        // Props that are bodies of their own it met in the step: the
        // crash rules on the real contact (its closing speed and both
        // masses), each meeting once ([`Destruction::crash_body`]).
        if let Some(place) = world.physics.vehicle_transform(id) {
            let db = &world.index.template_db;
            let sound = vehicle_sound_key(db, &v.spec.label, v.spec.model).unwrap_or(0);
            for (d, at, closing, prop_mass) in world.physics.vehicle_prop_hits(id) {
                // A state layer's prop, or one of the island's placed
                // objects that is a body of its own (q753e: the check's
                // was one of these, and no meeting was ever taken).
                let key = props.body_entity(d).map(StaticKey::Entity).or_else(|| {
                    world
                        .as_bodies()
                        .find(|(_, ids)| ids.contains(&d))
                        .map(|(i, _)| StaticKey::Object(i))
                });
                if let Some(key) = key {
                    met.push((
                        index,
                        d,
                        (key, at),
                        closing,
                        prop_mass,
                        Crasher {
                            place,
                            bounds: v.model.bounds,
                            velocity: before,
                            mass: v.spec.mass,
                            sound,
                        },
                    ));
                }
            }
        }
        let lap = {
            let now = std::time::Instant::now();
            hits += now - lap;
            now
        };
        let mut speed = before.length();
        if world.physics.vehicle_pulling(id) {
            speed = speed.max(PUSH_SPEED);
        }
        if speed < KNOCK_SPEED {
            continue;
        }
        let mass = v.spec.mass;
        let Some(place) = world.physics.vehicle_transform(id) else {
            continue;
        };
        let db = &world.index.template_db;
        let sound = vehicle_sound_key(db, &v.spec.label, v.spec.model).unwrap_or(0);
        let crasher = Crasher {
            place,
            bounds: v.model.bounds,
            velocity: before,
            mass,
            sound,
        };
        let touched = world
            .physics
            .vehicle_static_touches(id)
            .into_iter()
            .map(|(key, at, closing)| crate::destruct::Touch {
                key,
                at: Some(at),
                closing,
            })
            .collect();
        let (shifted, ploughed) = run_into(
            world,
            props,
            destruction,
            install,
            &crasher,
            touched,
            (speed, &v.spec.label, bed.map(|b| ((index, id), b))),
            |key, at, closing, mass| {
                heard.push(combat::LooseMet {
                    vehicle: index,
                    key,
                    at,
                    closing,
                    mass,
                });
            },
        );
        if shifted > 0.0 || ploughed {
            // What gave way didn't hold it: its speed and its spin as
            // they were, less what it gave the prop (playtest 2026-11-14:
            // a small prop it was turned and thrown by as by a wall).
            let keep = mass / (mass + shifted);
            let spin = world.physics.vehicle_spin_before(id);
            world.physics.set_vehicle_velocity(id, before * keep);
            world.physics.set_vehicle_spin(id, spin * keep);
            knocked.push((id, v.spec.label.clone(), before.y));
        }
        runs += lap.elapsed();
    }
    crate::spans::add("knocks: beds", on_beds);
    crate::spans::add("knocks: bodies met", hits);
    crate::spans::add("knocks: run into", runs);
    let met_at = std::time::Instant::now();
    let pairs: Vec<(usize, m2_engine::DebrisId)> = met.iter().map(|m| (m.0, m.1)).collect();
    let fresh = props.met_bodies(&pairs);
    for (index, d, (key, at), closing, prop_mass, crasher) in met {
        if !fresh.contains(&(index, d)) {
            continue;
        }
        // One it breaks is heard as it breaks.
        let broke = install.is_some_and(|install| {
            destruction.crash_body(world, props, install, &crasher, key, closing, prop_mass)
        });
        if !broke {
            heard.push(combat::LooseMet {
                vehicle: index,
                key,
                at,
                closing,
                mass: prop_mass,
            });
        }
    }
    crate::spans::add("knocks: crashes on bodies", met_at.elapsed());
    (knocked, heard)
}

/// What `vehicle` does to what it runs into: what its body touched in
/// the step (`touched`) and what its box meets ([`Destruction::crash`]):
/// what its weight breaks comes down, and what comes loose it knocks
/// loose with the weight and `speed` for it ([`KNOCK_RATIO`]: as fast as
/// it pushes, pulling against what holds it). Returns the mass it
/// shifted (kg) and whether it ploughed on through something it broke.
/// `label` names it for the log; `carrier` is the vehicle (its index and
/// id) and its load bed, for what stands on it to ride ([`on_bed`]).
/// `heard` is told each it knocks loose, where it met it, how fast it
/// closed on it and its mass ([`combat::LooseMet`]).
#[allow(clippy::too_many_arguments)]
fn run_into(
    world: &mut World,
    props: &mut Props,
    destruction: &mut Destruction,
    install: Option<&Install>,
    vehicle: &Crasher,
    mut touched: Vec<crate::destruct::Touch>,
    (speed, label, carrier): (f32, &str, Option<Carrier>),
    mut heard: impl FnMut(StaticKey, Vec3, f32, f32),
) -> (f32, bool) {
    // A building of a merged batch touched is its own placed object (a
    // shanty town's shack), where it is placed by its own model too.
    for t in &mut touched {
        t.key = world.as_object(t.key);
    }
    let mut seen = std::collections::HashSet::new();
    let mut keys: Vec<StaticKey> = touched
        .iter()
        .map(|t| t.key)
        .filter(|k| seen.insert(*k))
        .collect();
    let mass = vehicle.mass;
    let mut shifted = 0.0;
    let mut ploughed = false;
    let mut down = Vec::new();
    if let Some(install) = install {
        // What its body touched in the step counts as run into, as
        // what its box meets does.
        for c in destruction.crash(world, props, install, vehicle, &touched) {
            match c {
                Crashed::Down(key) => {
                    ploughed |= keys.contains(&key);
                    down.push(key);
                }
                Crashed::Loose(key) => {
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
        }
    }
    // What broke is not knocked loose as well, nor what rides on a
    // vehicle ([`Props::load`]). What stands on this one's load bed (a
    // prop resting on top of it, inside its footprint: PirCon002's rum
    // jugs) rides on it, not knocked loose by it (inferred: the game's
    // goods ride a driven truck).
    keys.retain(|k| match *k {
        _ if down.contains(k) => false,
        StaticKey::Entity(e) if props.is_cargo(e) => false,
        StaticKey::Entity(e) => match carrier {
            Some((carrier, bed))
                if on_bed(props, vehicle, bed, e) && props.load(&mut world.physics, e, carrier) =>
            {
                eprintln!("cargo: {e:#x} rides on the {label}");
                false
            }
            Some(_) => {
                if std::env::var_os("M2_CARGO_LOG").is_some() {
                    let l = props
                        .centre(e)
                        .map(|c| vehicle.place.inverse().transform_point3(c));
                    eprintln!(
                        "cargo: {e:#x} at {l:?} of the {label}, box {:?}",
                        vehicle.bounds
                    );
                }
                true
            }
            None => true,
        },
        _ => true,
    });
    for key in keys {
        let (loose, template) = match key {
            StaticKey::Object(i) => (world.loose_mass(i), world.index.objects[i].template),
            StaticKey::Entity(e) => (
                props.loose_mass(&world.physics, e),
                props.get(e).map_or(0, |(p, _)| p.template),
            ),
            _ => (None, 0),
        };
        // What its template says a vehicle this light doesn't break (a
        // wall a jeep runs into) stands, loose or not.
        let holds = world
            .index
            .template_db
            .crashable
            .get(&template)
            .is_some_and(|c| c.how == CrashHow::Breaks && mass < c.takes);
        let Some(m) = loose.filter(|&m| !holds && mass * speed >= KNOCK_RATIO * m) else {
            continue;
        };
        // A fake physics prop (most light ones) is felt as at most a
        // fiftieth of the vehicle (its `FakeToRealMassRatio`, the 360's
        // mass changer on the contact: [`m2_engine::durability::FakeMass`]).
        let raw = m;
        let fake = world.index.template_db.fake_masses.get(&template).copied();
        let m = fake.map_or(m, |f| f.felt(m, mass));
        let (fling, topple) = flung(vehicle.velocity, mass, m);
        let knocked = match key {
            StaticKey::Object(i) => world.knock(i, fling, topple),
            // A prop that comes loose is a body of its own: the vehicle
            // meets it in the physics, and the crash rules take the real
            // contact ([`Destruction::crash_body`]).
            StaticKey::Entity(_) => false,
            _ => false,
        };
        if knocked {
            shifted += m;
            let (at, closing) = knocked_at(vehicle, &touched, key);
            heard(key, at, closing, raw);
            eprintln!(
                "knocked loose: {key:?} ({raw:.0} kg, felt as {m:.0}; {}) by the {label} at {speed:.1} m/s",
                match fake {
                    Some(f) if f.fake => "fake physics",
                    Some(_) => "real physics",
                    None => "no _PropPhysics",
                }
            );
        }
    }
    (shifted, ploughed)
}

/// Where `vehicle` met what is under `key`, and how fast it closed on it:
/// the hardest of the places it `touched` it; its middle at its whole speed
/// for what only its box meets (inferred: there is no contact).
fn knocked_at(
    vehicle: &Crasher,
    touched: &[crate::destruct::Touch],
    key: StaticKey,
) -> (Vec3, f32) {
    let (lo, hi) = vehicle.bounds;
    let middle = vehicle.place.transform_point3((lo + hi) * 0.5);
    touched
        .iter()
        .filter(|t| t.key == key)
        .max_by(|a, b| a.closing.total_cmp(&b.closing))
        .map_or((middle, vehicle.velocity.length()), |t| {
            (t.at.unwrap_or(middle), t.closing)
        })
}

/// How what a vehicle of `mass` (kg) going at `velocity` (m/s) knocks
/// loose, `shifted` kg of it, is flung: its velocity, a little faster than
/// the two would go on together and up ([`FLING`], [`FLING_UP`]), and its
/// spin, toppling the way it was hit ([`TOPPLE`]). What a vehicle breaks
/// apart goes the same way ([`Destruction::crash`]).
pub(crate) fn flung(velocity: Vec3, mass: f32, shifted: f32) -> (Vec3, Vec3) {
    let ahead = velocity.with_y(0.0);
    let fling = velocity * (mass / (mass + shifted)) * FLING + Vec3::Y * FLING_UP;
    let topple = Vec3::Y.cross(ahead.normalize_or_zero()) * (ahead.length() * TOPPLE);
    (fling, topple)
}

/// Blasts knock loose what comes loose within `reach` (as far as they
/// hurt people), thrown out and up as people are, harder the nearer; a
/// support `strike`'s the sturdy too.
/// The template database's blasts the alpha's own stand for: a rocket's,
/// a grenade's or a shell's (combat doesn't yet tell them apart, so the
/// first of these found), and the satellite bomb's and its frag's.
const ROCKET_BLASTS: [&str; 4] = [
    "Explosion (Handheld RPG)",
    "Explosion (RPG)",
    "Explosion (AT Rocket)",
    "Explosion (AT Missile)",
];
const BOMB_BLAST: &str = "Explosion (Airstike Bomb)";
const BOMB_FRAG: &str = "Explosion (Airstrike Frag)";

/// What the script of the blast `name` does to the light, if it does
/// ([`m2_game::atmosphere_script`]): seconds until, and the light.
fn blast_light(db: &Templates, name: &str) -> Option<(f32, ScriptAtmosphere)> {
    // `M2_BLAST_LIGHT=off` leaves the light alone (to measure against).
    if std::env::var("M2_BLAST_LIGHT").is_ok_and(|v| v == "off") {
        return None;
    }
    template_light(db, db.id(name)?)
}

/// The templates the effects `asked` bring into being as blasts and shots
/// ([`FxTemplate::Id`](combat::FxTemplate::Id)), each with what its links
/// bring into being with it. One its source keeps asking for isn't counted.
fn spawned(asked: &[combat::GameFx], db: &Templates) -> Vec<u32> {
    asked
        .iter()
        .filter(|fx| fx.hold.is_none())
        .filter_map(|fx| match fx.template {
            combat::FxTemplate::Id(id) => Some(id),
            _ => None,
        })
        .flat_map(|id| with_links(id, db))
        .collect()
}

/// Template `id` and what its links bring into being with it.
fn with_links(id: u32, db: &Templates) -> Vec<u32> {
    crate::particles::link_tree(id, &db.links)
        .into_iter()
        .map(|(child, ..)| child)
        .collect()
}

/// What the script of template `id` does to the light when its object
/// comes into being, if it does ([`m2_game::atmosphere_script`]): seconds
/// until, and the light. A script the light's runner can't run (most
/// objects' scripts need the game's other libraries) reads as none.
fn template_light(db: &Templates, id: u32) -> Option<(f32, ScriptAtmosphere)> {
    let bytes = db.blast_scripts.get(&id)?;
    let chunk = m2_assets::lua::Chunk::from_asset(bytes).ok()?;
    let light = m2_game::atmosphere_script::activation_light(&chunk)
        .ok()
        .flatten();
    if let Some((after, l)) = &light {
        eprintln!(
            "atmosphere: template {id:08x}'s script sets the light after {after} s ({} values, restored over {:?} s)",
            l.edits.len(),
            l.restore
        );
    }
    light
}

/// The first of `names` the template database gives a blast.
fn explosion(db: &Templates, names: &[&str]) -> Option<Explosion> {
    names
        .iter()
        .find_map(|n| db.explosions.get(&db.id(n)?).copied())
}

/// An ordinary blast's reach and damage, heart to edge: a rocket's from
/// the template database, else combat's own reach and 100 to nothing.
pub(crate) fn blast_strength(db: &Templates) -> (f32, f32, f32) {
    explosion(db, &ROCKET_BLASTS).map_or((combat::REACH, 100.0, 0.0), |e| {
        (e.radius, e.damage, e.least)
    })
}

/// The RPG's frag (`Explosion (Handheld RPG)` links `Explosion (Handheld
/// RPG Frag)` as its `Frag`, PC data).
const ROCKET_FRAG: &str = "Explosion (Handheld RPG Frag)";

/// What an ordinary blast (a rocket's: combat doesn't yet tell them
/// apart) does to what stands around it, as the data has an RPG's: its
/// explosion (`Explosion`, 200 to nothing over 5 m), its frag (`Bullet`,
/// 300 to 40 over 15 m), each at `at` (the rocket's own `Damage` goes to
/// what it struck, not about it: [`Combat::struck`], from the 360's
/// projectile hit). Those the data doesn't give are
/// left out; with none, combat's own reach and 100 to nothing.
pub(crate) fn rocket_blasts(db: &Templates, at: Vec3) -> Vec<Blast> {
    let mut out: Vec<Blast> = [explosion(db, &ROCKET_BLASTS), explosion(db, &[ROCKET_FRAG])]
        .into_iter()
        .flatten()
        .map(|e| of_explosion(e, at))
        .collect();
    if out.is_empty() {
        let (radius, damage, least) = blast_strength(db);
        out.push(Blast {
            at,
            radius,
            damage,
            least,
            kind: 0,
            push: BlastPush {
                at,
                radius,
                force: EXPLOSIVE_FORCE,
            },
        });
    }
    crate::destruct::together(out)
}

/// What a blast gone off at `at` (blast `of`, where known) wears down of
/// the world: its explosion template's own `Explosive`, in its own
/// `DamageKey` column (0x82291640 reads the blast's own, 0x82398FC0).
/// The rockets' (by name), and one whose template isn't known or has no
/// `Explosive`, are an RPG's with its frag ([`rocket_blasts`]). `None`
/// for the satellite bomb's, whose blasts wear the world where it lands
/// ([`bomb_blasts`]). (From #720.)
pub(crate) fn went_off_blasts(
    db: &Templates,
    at: Vec3,
    of: Option<combat::Blasted>,
) -> Option<Vec<Blast>> {
    let template = match of {
        Some(combat::Blasted::Id(t)) => Some(t),
        Some(combat::Blasted::Named(n)) if n == combat::fx::BOMB => return None,
        Some(combat::Blasted::Named(n)) => db.id(n),
        None => None,
    };
    let rocket = |t: u32| ROCKET_BLASTS.iter().any(|n| db.id(n) == Some(t));
    Some(
        match template
            .filter(|&t| !rocket(t))
            .and_then(|t| db.explosions.get(&t))
        {
            Some(&e) => vec![of_explosion(e, at)],
            None => rocket_blasts(db, at),
        },
    )
}

/// The log line for a blast `of` that wears the world as itself (its own
/// template's `Explosive` and `DamageKey` column, [`went_off_blasts`]),
/// not as an RPG's: `None` for one worn as an RPG's.
fn own_column_line(
    db: &Templates,
    of: Option<combat::Blasted>,
    blasts: &[Blast],
) -> Option<String> {
    let t = match of? {
        combat::Blasted::Id(t) => t,
        combat::Blasted::Named(n) => db.id(n)?,
    };
    let e = db.explosions.get(&t)?;
    let [b] = blasts else { return None };
    (b.kind == e.kind && b.damage == e.damage).then(|| {
        format!(
            "blast: {} wears the world as itself (column {:08x}, {} over {} m)",
            db.names.get(&t).map_or("?", String::as_str),
            b.kind,
            b.damage,
            b.radius
        )
    })
}

/// What ordnance leaving the explosions `ids` at `at` does to what
/// stands there: each one's blast, pushing with the strongest of them, and
/// what their timers set off after (seconds, and the blast: the satellite
/// bomb's and the cruise missile's final strike, 2 s on).
fn strike_blasts(
    db: &Templates,
    ids: &[u32],
    at: Vec3,
) -> (Vec<Blast>, Vec<(f32, m2_engine::weapons::Blast)>) {
    let wears = ids
        .iter()
        .filter_map(|id| Some(of_explosion(*db.explosions.get(id)?, at)))
        .collect();
    let later = ids
        .iter()
        .filter_map(|id| {
            let timer = db.ordnance.timers.get(id)?;
            Some((timer.seconds, crate::mines::blast_of(db, timer.spawns?)?))
        })
        .collect();
    (crate::destruct::together(wears), later)
}

/// The air strike bomb's blasts going off at `at`: its explosion and its
/// frag, as the data has them (combat's own where it hasn't).
pub(crate) fn bomb_blasts(db: &Templates, at: Vec3) -> Vec<Blast> {
    let blasts = [(BOMB_BLAST, combat::BOMB), (BOMB_FRAG, combat::BOMB_FRAG)].map(
        |(name, (radius, damage))| match explosion(db, &[name]) {
            Some(e) => of_explosion(e, at),
            None => Blast {
                at,
                radius,
                damage,
                least: 0.0,
                kind: 0,
                push: BlastPush {
                    at,
                    radius,
                    force: EXPLOSIVE_FORCE,
                },
            },
        },
    );
    crate::destruct::together(blasts.to_vec())
}

/// The `MaxForce` an `Explosive` has when its template gives none (the
/// schema's default, 0x823EF9F0), for a blast not found in the data.
const EXPLOSIVE_FORCE: f32 = 500.0;

/// Explosion `e` going off at `at` as a blast that wears things down and
/// pushes what it breaks.
fn of_explosion(e: Explosion, at: Vec3) -> Blast {
    Blast {
        at,
        radius: e.radius,
        damage: e.damage,
        least: e.least,
        kind: e.kind,
        push: BlastPush {
            at,
            radius: e.radius,
            force: e.force,
        },
    }
}

/// Whether an ordinary blast throws loose what template `t`'s objects
/// are: a light physics prop (`_PropPhysics`, not one of the heavy ones:
/// a chair, a box, a barricade), or what the damage table's row for it
/// takes something of a blast's explosion or frag (`Explosion`,
/// `Bullet`: a lamp, a fence). A wall (`Building`) or a shipping
/// container (`Tank`, 20,000 kg) takes nothing of either and stands, its
/// breakable parts with it; one with no row is thrown as before.
fn blown_loose(db: &Templates, t: u32) -> bool {
    if let Some(p) = db.prop_physics.get(&t) {
        return !p.heavy;
    }
    let (Some(&row), Some(table)) = (db.modifiers.get(&t), db.damage.as_ref()) else {
        return true;
    };
    ["Explosion", "Bullet"].iter().any(|k| {
        table
            .scale(row, m2_assets::name_hash(k))
            .is_some_and(|s| s > 0.0)
    })
}

/// What a pickup of template `t` weighs, if it is a physics prop
/// (`_PropPhysics`): kilograms and its gravity scale.
pub(crate) fn pickup_weight(db: &m2_engine::Templates, t: u32) -> Option<(f32, f32)> {
    let p = db.prop_physics.get(&t)?;
    Some((p.kg(), db.gravity_scales.get(&t).copied().unwrap_or(1.0)))
}

/// Vehicles on the move throw the physics props lying to be taken that
/// they run into, as they knock props loose ([`flung`]).
fn run_over_pickups(
    world: &mut World,
    flights: &mut crate::flights::Flights,
    vehicles: &[ParkedVehicle],
) {
    for v in vehicles {
        let Some(id) = v.id else { continue };
        let Some(place) = world.physics.vehicle_transform(id) else {
            continue;
        };
        let velocity = world.physics.vehicle_velocity(id);
        let db = &world.index.template_db;
        let threw = flights.run_over(
            &mut world.physics,
            (place, v.model.bounds, velocity, v.spec.mass),
            |t| pickup_weight(db, t),
            flung,
        );
        if threw > 0 {
            eprintln!("pickups: the {} throws {threw}", v.spec.label);
        }
    }
}

/// Blasts throw the physics props lying to be taken (the weapons and
/// grenades soldiers leave) within each one's reach, as it pushes them
/// ([`BlastPush::throw`], each taken as a point: none is anywhere near
/// the 2 m³ the push is full up to).
fn blast_pickups(world: &mut World, flights: &mut crate::flights::Flights, pushes: &[BlastPush]) {
    let db = &world.index.template_db;
    for push in pushes {
        let threw = flights.blow(
            &mut world.physics,
            &[push.at],
            push.radius,
            |t| pickup_weight(db, t),
            |_, at, _| push.throw(at, at, 1.0),
        );
        if threw > 0 {
            eprintln!("pickups: a blast throws {threw}");
        }
    }
}

/// What `pushes` knock loose within each one's reach (what comes loose:
/// a lamp, a fence, a chair) flies as the blast pushes it, by its own
/// box and its template's `ExplosionFudge` ([`BlastPush::throw`], the 360
/// code's push on what moves, 0x8215CBC8). An ordinary blast knocks loose
/// only what [`blown_loose`] says; a `strike` (an air strike's) all of it.
fn blast_loose(
    world: &mut World,
    props: &mut Props,
    pushes: &[BlastPush],
    strike: bool,
) -> Vec<StaticKey> {
    let mut thrown = Vec::new();
    let fudge = |db: &Templates, t: u32| db.explosion_fudges.get(&t).copied().unwrap_or(1.0);
    for push in pushes {
        props.blast(*push);
        for (i, _) in world.loose_near(push.at, push.radius) {
            let o = world.index.objects[i];
            let db = &world.index.template_db;
            if !strike && !blown_loose(db, o.template) {
                continue;
            }
            let placed = Mat4::from_rotation_translation(o.rotation, o.position);
            let (lo, hi) = world.object_model(i).map_or((o.position, o.position), |m| {
                crate::props::box_around(placed, m.bounds)
            });
            let (velocity, spin) = push.throw(lo, hi, fudge(db, o.template));
            world.knock(i, velocity, spin);
        }
        for (e, _) in props.loose_near(&world.physics, push.at, push.radius, strike) {
            let Some((p, template)) = props.get(e).map(|(p, _)| (p.position, p.template)) else {
                continue;
            };
            let db = &world.index.template_db;
            if !strike && !blown_loose(db, template) {
                continue;
            }
            let (lo, hi) = props
                .placed_bounds(e)
                .map_or((p, p), |(at, bounds)| crate::props::box_around(at, bounds));
            let (velocity, spin) = push.throw(lo, hi, fudge(db, template));
            if props.knock(&mut world.physics, e, velocity, spin, strike) {
                props.blast_thrown(&mut world.physics, e);
                thrown.push(StaticKey::Entity(e));
            }
        }
        // The island's placed objects that are bodies of their own:
        // pushed where they lie, as a blast pushes any moving body it
        // reaches (0x8215C560 -> 0x8215CBC8), and handed to the disposer
        // as every object a blast pushes is (0x82289F40 -> 0x82246A08).
        let island: Vec<(usize, Vec<m2_engine::DebrisId>)> = world
            .as_bodies()
            .map(|(i, ids)| (i, ids.to_vec()))
            .collect();
        for (i, ids) in island {
            let Some(&first) = ids.first() else { continue };
            let Some(at) = world.physics.debris_place(first) else {
                continue;
            };
            let centre = at.w_axis.truncate();
            let o = world.index.objects[i];
            let half = world
                .object_model(i)
                .map_or(Vec3::splat(0.5), |m| (m.bounds.1 - m.bounds.0) * 0.5);
            if centre.distance(push.at) - half.length() > push.radius {
                continue;
            }
            let db = &world.index.template_db;
            if !strike && !blown_loose(db, o.template) {
                continue;
            }
            let (velocity, _) = push.throw(centre - half, centre + half, fudge(db, o.template));
            for d in ids {
                world.physics.push_debris(d, velocity);
            }
            props.island_thrown(&mut world.physics, i, first, half.length());
            thrown.push(StaticKey::Object(i));
        }
        for i in props.take_disposed_island() {
            world.dispose(i);
        }
        // Props that are bodies of their own: pushed where they now lie,
        // as a blast pushes any moving body it reaches (0x8215C560 ->
        // 0x8215CBC8), each body by the push on the prop's box.
        for (e, template, ids, (lo, hi)) in props.bodies_near(&world.physics, push.at, push.radius)
        {
            let db = &world.index.template_db;
            if !strike && !blown_loose(db, template) {
                continue;
            }
            let (velocity, _) = push.throw(lo, hi, fudge(db, template));
            for d in ids {
                world.physics.push_debris(d, velocity);
            }
            props.blast_thrown(&mut world.physics, e);
            thrown.push(StaticKey::Entity(e));
        }
    }
    thrown
}

/// What the island's explosives' models start on entering the states the
/// fight put them in ([`Combat::explosive_states`]): each effect their
/// part states start there (`StartEmitter`), on its node, or at the
/// object for a locator the model doesn't carry (inferred), each running
/// as long as its template says (the fuel tanks' fire jets 10 s, their
/// wreck's smoke 100 s). Asked of the particles as the fight's own are.
fn state_effects(world: &World, explosives: &[combat::Explosive], combat: &mut Combat) {
    for (i, state) in std::mem::take(&mut combat.explosive_states) {
        let (Some(o), Some(model)) = (world.index.objects.get(i), world.object_model(i)) else {
            continue;
        };
        let placed = Mat4::from_rotation_translation(o.rotation, o.position);
        start_state(&model.state_fx, state, (i, placed), explosives, combat);
    }
}

/// Starts those of `effects` that are `state`'s, of object `i` standing at
/// `placed` ([`state_effects`]): not hers if another's strike hurt it last.
fn start_state(
    effects: &[m2_engine::StateFx],
    state: u32,
    (i, placed): (usize, Mat4),
    explosives: &[combat::Explosive],
    combat: &mut Combat,
) {
    let mut shows = Vec::new();
    for fx in effects.iter().filter(|fx| fx.state == state) {
        // From the 360 code: 0x8222FA68 starts nothing on a hardpoint
        // the model doesn't have (0x8241E720 finds no node, and a prop
        // has no skeleton to look in).
        let Some(at) = fx.at else {
            eprintln!(
                "state effect: {:08x} of object {i} names no node of its model: not started",
                fx.effect
            );
            continue;
        };
        shows.push((fx.effect, placed.transform_point3(at)));
    }
    let others = explosives.iter().any(|e| e.object == i && e.by_another);
    combat.state_shows_of(None, shows, others);
}

/// Keeps each crewed vehicle's exhaust effects going at their nodes
/// (`m2_engine::vehicle_parts`; the heat haze is drawn with the vehicle),
/// however far off: from the 360 code, 0x822772B0 and 0x822766F0 look at
/// no distance.
fn exhaust_smoke(
    world: &World,
    vehicles: &[ParkedVehicle],
    smokes: &HashMap<(u32, String), Vec<(usize, u32)>>,
    player: Option<&crate::player::Player>,
    combat: &mut Combat,
) {
    let Some(player) = player else {
        return;
    };
    for (i, v) in vehicles.iter().enumerate() {
        if !v.exhausting(player.driving == Some(i)) {
            continue;
        }
        let key = (v.spec.model, v.spec.label.clone());
        let Some(parts) = smokes.get(&key).filter(|p| !p.is_empty()) else {
            continue;
        };
        let Some(at) = v.id.and_then(|id| world.physics.vehicle_transform(id)) else {
            continue;
        };
        for (k, &(node, effect)) in parts.iter().enumerate() {
            let Some(rest) = v.spec.rest.get(node) else {
                continue;
            };
            combat.game_fx.push(combat::GameFx {
                template: combat::FxTemplate::Hash(effect),
                at: (at * *rest).w_axis.truncate(),
                hold: Some(0xe000_0000_0000_0000 | (i as u64) << 8 | k as u64),
                turn: None,
                // On its node (the link table, 0x83656008): it rides with
                // the vehicle.
                owner: Some({
                    let (_, turn, place) = rest.to_scale_rotation_translation();
                    (combat::vehicle_owner(i), place, turn)
                }),
                surface: None,
            });
        }
    }
}

/// How much of vehicle `v`'s box, standing at `at`, is under water, 0 to 1
/// ([`box_under_water`]).
pub(crate) fn under_water(physics: &Physics, v: &ParkedVehicle, at: Mat4) -> f32 {
    box_under_water(physics, v.spec.bounds, at)
}

/// How much of box `lo` to `hi`, standing at `at`, is under the water over
/// its middle, 0 to 1 (none where there is none).
///
/// From the 360 code: both its queries (0x821D1498, 0x821D15A0) read the
/// level at the point off the water heights (0x821D28D8, between the four
/// grid points round it), so a river or a pool counts as the sea does. The
/// port read the sea's level alone: the first contract's AMX30 crossed the
/// villa's moat without a second of it counted (#1551).
fn box_under_water(physics: &Physics, (lo, hi): (Vec3, Vec3), at: Mat4) -> f32 {
    let (mut bottom, mut top) = (f32::MAX, f32::MIN);
    for x in [lo.x, hi.x] {
        for y in [lo.y, hi.y] {
            for z in [lo.z, hi.z] {
                let y = at.transform_point3(Vec3::new(x, y, z)).y;
                bottom = bottom.min(y);
                top = top.max(y);
            }
        }
    }
    // The 360 first asks whether its bottom is under the sea's first wave
    // there at all ([`m2_engine::sea::below`], 0x821A7DD0); inferred: from
    // its box's bottom under its middle.
    let middle = at.transform_point3((lo + hi) * 0.5);
    let Some(level) = physics.water_at(middle.x, middle.z) else {
        return 0.0;
    };
    if m2_engine::sea::below(level, middle.x, bottom, middle.z, physics.time()) {
        m2_engine::durability::submerged_share(bottom, top, level)
    } else {
        0.0
    }
}

/// A vehicle of ours (not the mission's or the island's) still to park.
/// One that went with its layer has no guid or spot either, but is gone
/// (#1530: a retry's old jeeps were parked again ahead of her).
pub(crate) fn parkable(v: &ParkedVehicle) -> bool {
    !v.gone && v.id.is_none() && v.guid.is_none() && v.spot.is_none()
}

/// The nearest spot to `from` where the water (`water`: its height at
/// x, z) stands more than `depth` metres over the ground there (`ground`:
/// its height at x, z), on the water's surface: rings out every 20 m to
/// 600 m. For `--sink-check` (a car put in water deeper than it is
/// tall). `None` where there is none.
pub(crate) fn deep_spot(
    from: Vec3,
    ground: impl Fn(f32, f32) -> Option<f32>,
    water: impl Fn(f32, f32) -> Option<f32>,
    depth: f32,
) -> Option<Vec3> {
    for r in (0..=600).step_by(20) {
        let n = (r / 5).max(1);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            let (x, z) = (from.x + a.sin() * r as f32, from.z + a.cos() * r as f32);
            if let (Some(w), Some(g)) = (water(x, z), ground(x, z))
                && w - g > depth
            {
                return Some(Vec3::new(x, w, z));
            }
        }
    }
    None
}

/// Keeps the spray and wakes of each vehicle moving through water going at
/// their nodes, each between its own speeds ([`m2_engine::water_effects`]).
fn water_effects(
    world: &World,
    vehicles: &[ParkedVehicle],
    splashes: &HashMap<(u32, String), Vec<(Mat4, WaterEffect)>>,
    combat: &mut Combat,
) {
    if world.physics.water().is_none() {
        return;
    }
    for (i, v) in vehicles.iter().enumerate() {
        let key = (v.spec.model, v.spec.label.clone());
        let Some(effects) = splashes.get(&key).filter(|e| !e.is_empty()) else {
            continue;
        };
        let Some((id, at)) =
            v.id.and_then(|id| Some((id, world.physics.vehicle_transform(id)?)))
        else {
            continue;
        };
        let speed = world.physics.vehicle_velocity(id).length();
        let share = world
            .physics
            .boat_in_water(id)
            .unwrap_or_else(|| under_water(&world.physics, v, at));
        let shown = water_effects_of(i, effects, at, share, speed);
        combat.game_fx.extend(shown);
    }
}

/// The source keys of [`water_effects`], by their top four bits.
const WATER_KEYS: u64 = 0xd000_0000_0000_0000;

/// Whether held effect `key` is a vehicle's spray or wake: one started
/// again once it is gone ([`m2_engine::particles::Particles::renew`]).
pub(crate) fn water_key(key: u64) -> bool {
    key & 0xf000_0000_0000_0000 == WATER_KEYS
}

/// What [`water_effects`] keeps going on vehicle `i` at `at`, with `share` of it in the water at `speed`, m/s.
pub(crate) fn water_effects_of<'a>(
    i: usize,
    effects: &'a [(Mat4, WaterEffect)],
    at: Mat4,
    share: f32,
    speed: f32,
) -> impl Iterator<Item = combat::GameFx> + 'a {
    effects
        .iter()
        .enumerate()
        .filter(move |(_, (_, e))| e.shows(share, speed))
        .map(move |(k, (place, e))| {
            let (_, turn, place) = place.to_scale_rotation_translation();
            combat::GameFx {
                template: combat::FxTemplate::Id(e.effect),
                at: at.transform_point3(place),
                hold: Some(WATER_KEYS | (i as u64) << 8 | k as u64),
                turn: None,
                // On its node (the link table, 0x83656008): it rides with
                // the vehicle.
                owner: Some((combat::vehicle_owner(i), place, turn)),
                surface: None,
            }
        })
}

impl Game {
    /// Logs each island vehicle placed before this step, after its very
    /// first physics step: how far it moved and turned, its speed and spin,
    /// its wheels down and each spring's squeeze from its rest length, and
    /// what its body touches. A spring launch (squeezed springs, a speed up)
    /// tells apart from a shove (a touch, a speed level).
    ///
    /// The ones in [`FIRST_STEPS_WATCHED`] are then watched until they
    /// rest (still [`WATCH_REST`] s after moving) or [`WATCH_LONGEST`] s
    /// pass: an event line the first step each passes each of
    /// [`WATCH_SPEEDS`] (what touches it, its driver and crew, each wheel's
    /// drive and brake, where it is, the step and time, how far it jumped
    /// that step, and every vehicle in the scene that is this entity, the
    /// layers' or the scripts'), a line for any jump over 1 m in a step,
    /// and a short line each second (where, speed, up). Log only.
    fn log_first_steps(&mut self, dt: f32) {
        if self.just_placed.is_empty() {
            return;
        }
        let Some(world) = self.scene.world.as_ref() else {
            return;
        };
        let physics = &world.physics;
        let mut keep = Vec::new();
        for mut w in std::mem::take(&mut self.just_placed) {
            let id = w.id;
            let Some(m) = physics.vehicle_transform(id) else {
                eprintln!(
                    "watch: island vehicle {:#x}: its body is gone at step {}",
                    w.entity,
                    w.n + 1
                );
                continue;
            };
            w.n += 1;
            let n = w.n;
            let t = n as f32 * dt;
            let (_, now_turn, now) = m.to_scale_rotation_translation();
            let v = physics.vehicle_velocity(id);
            let vehicle = self.scene.vehicles.iter().find(|c| c.id == Some(id));
            let label = vehicle.map_or("?", |c| c.spec.label.as_str());
            let touching = || -> String {
                physics
                    .vehicle_touching(id)
                    .iter()
                    .map(|(k, at, _)| format!("{k:?} at {at:.2}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            if n == 1 {
                let (down, wheels) = physics.vehicle_contacts(id);
                let squeeze: Vec<String> = physics
                    .vehicle_suspension(id)
                    .iter()
                    .map(|s| format!("{s:.3}"))
                    .collect();
                eprintln!(
                    "first step: island vehicle {:#x} {label} ({:?}): moved {:.3} (dy {:+.3}), turned {:.2} deg, v {v:.3} (up {:+.3}), spin {:.3}, wheels down {down} of {wheels}, springs squeezed [{}] m, touching [{}], bodies [{}]",
                    w.entity,
                    id,
                    now.distance(w.put),
                    now.y - w.put.y,
                    w.turn.angle_between(now_turn).to_degrees(),
                    v.y,
                    physics.vehicle_spin(id),
                    squeeze.join(", "),
                    touching(),
                    physics.vehicle_touching_bodies(id).join("; ")
                );
            }
            // Its springs' first kick, step by step: the 360's first wheel
            // step finds no ground, the second kicks (Xenia parkedcar1:
            // -0.15, then the kick).
            if (2..=3).contains(&n) {
                eprintln!(
                    "first steps: island vehicle {:#x} {label}: step {n} v_y {:+.3} (first wheel step without ground: the 360's L mode), asleep {}",
                    w.entity,
                    v.y,
                    physics.vehicle_asleep(id)
                );
            }
            // A watched vehicle's springs, step by step, its first 60 steps:
            // each spring's length, ground and push, and its body's v and w
            // (to set against Xenia sub1's per-frame W+0x08, v and w).
            if FIRST_STEPS_WATCHED.contains(&w.entity) && n <= 60 {
                let springs: Vec<String> = physics
                    .vehicle_spring_steps(id)
                    .iter()
                    .map(|(cur, down, push)| {
                        format!("{cur:+.3}{} {push:.0}", if *down { "" } else { " off" })
                    })
                    .collect();
                eprintln!(
                    "springs: island vehicle {:#x} {label} step {n}: v {v:.3} w {:.3}; [{}]",
                    w.entity,
                    physics.vehicle_spin(id),
                    springs.join("; ")
                );
            }
            if !FIRST_STEPS_WATCHED.contains(&w.entity) {
                // Logged through its first contact (step 3), then let go.
                if n < 3 {
                    keep.push(w);
                }
                continue;
            }
            let speed = v.length();
            let jump = now.distance(w.last);
            for (k, &limit) in WATCH_SPEEDS.iter().enumerate() {
                if speed <= limit || w.crossed & (1 << k) != 0 {
                    continue;
                }
                w.crossed |= 1 << k;
                let forces: Vec<String> = physics
                    .vehicle_wheel_forces(id)
                    .iter()
                    .map(|(f, b)| format!("{f:.0}/{b:.0}"))
                    .collect();
                let index = self.scene.vehicles.iter().position(|c| c.id == Some(id));
                let her = index.is_some_and(|i| {
                    self.scene
                        .player
                        .as_ref()
                        .is_some_and(|p| p.driving == Some(i))
                });
                let crew = vehicle.map_or(0, |c| c.crew.len());
                let copies: Vec<String> = self
                    .scene
                    .vehicles
                    .iter()
                    .filter(|c| {
                        c.spot.is_some_and(|(e, _, _)| e == w.entity) || c.guid == Some(w.entity)
                    })
                    .map(|c| {
                        let at =
                            c.id.and_then(|i| physics.vehicle_transform(i))
                                .map_or("unplaced".to_owned(), |m| {
                                    format!("{:.2}", m.w_axis.truncate())
                                });
                        let whose = if c.guid.is_some() {
                            "the scripts'"
                        } else {
                            "the layers'"
                        };
                        format!("{whose} {:?} at {at}", c.id)
                    })
                    .collect();
                eprintln!(
                    "watch: island vehicle {:#x} {label} passed {limit} m/s at step {n} ({t:.2} s): at {now:.2}, v {v:.2}, moved {:.2} from where put, jumped {jump:.2} this step, up {:.3}; touching [{}]; driver her {her}, crew {crew}; wheel drive/brake [{}]; copies of this entity in the scene [{}]",
                    w.entity,
                    now.distance(w.put),
                    m.y_axis.y,
                    touching(),
                    forces.join(", "),
                    copies.join("; ")
                );
            }
            if jump > 1.0 {
                eprintln!(
                    "watch: island vehicle {:#x} {label} jumped {jump:.2} m at step {n} ({t:.2} s), to {now:.2}",
                    w.entity
                );
            }
            if n % ((1.0 / dt).round().max(1.0) as u32) == 0 {
                eprintln!(
                    "watch: island vehicle {:#x} {label} at {t:.1} s: at {now:.2}, v {v:.2}, up {:.3}, {:.2} m from where put",
                    w.entity,
                    m.y_axis.y,
                    now.distance(w.put)
                );
            }
            w.last = now;
            w.moved |= speed > WATCH_SPEEDS[0];
            w.still = if speed < 0.05 { w.still + dt } else { 0.0 };
            let rested = w.moved && w.still >= WATCH_REST;
            if rested || t >= WATCH_LONGEST {
                eprintln!(
                    "watch: island vehicle {:#x} {label} {} at {t:.1} s: at {now:.2}, {:.2} m from where put, turned {:.1} deg",
                    w.entity,
                    if rested {
                        "rests"
                    } else {
                        "watched long enough"
                    },
                    now.distance(w.put),
                    w.turn.angle_between(now_turn).to_degrees()
                );
                continue;
            }
            keep.push(w);
        }
        self.just_placed = keep;
    }

    /// The authored turn of the layers' parked vehicle `entity`, if one
    /// was placed as authored ([`place`]).
    pub fn authored_turn(&self, entity: u32) -> Option<Quat> {
        self.authored.get(&entity).copied()
    }
}

/// How [`place`] puts a vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Put {
    /// As its layer authored it: this whole turn, no fit, no drop.
    Authored(Quat),
    /// The same, all round it having loaded: over whatever ground is under
    /// it within [`RAISED_OVER`] (AllCon003's third anti-air tank, 5 m up).
    Raised(Quat),
    /// A helicopter its pilot flies at once: as authored, but with nothing
    /// needed under it (it may be in the air).
    Flown(Quat),
    /// Where the scripts said (`Pg.Spawn`, or moved since): upright at the
    /// yaw, no fit, no drop.
    Given,
    /// On the ground under it, fitted to it and let go over it (invented).
    Rest,
}

/// The island vehicles [`Game::log_first_steps`] watches after they are
/// placed (#766's B, C and E spots: the Phoenix, the Van (Green) and the
/// M151 that left their authored places after their first second).
const FIRST_STEPS_WATCHED: [u32; 7] = [
    0x10_d5d8,
    0x12_b8fc,
    0x13_3ba2,
    // The Fuel and Box Trailers by AllCon003's dock (#769: the Fuel
    // Trailers ease 0.78 m back along their length after their kick, the
    // Box Trailers not).
    0xf_0309,
    0xf_030b,
    0x1000_1ea5,
    0x1000_1ea6,
];
/// The speeds whose first passing is logged, m/s.
const WATCH_SPEEDS: [f32; 2] = [0.5, 2.0];
/// Still this long, s, after moving: rested, the watch ends.
const WATCH_REST: f32 = 1.0;
/// The longest a watch lasts, s.
const WATCH_LONGEST: f32 = 60.0;

/// One island vehicle [`Game::log_first_steps`] watches.
impl Watched {
    /// Watched from where vehicle `id` (layer entity or guid `entity`) was
    /// just put, `m`.
    pub(crate) fn new(entity: u32, id: m2_engine::VehicleId, m: Mat4) -> Self {
        let (_, turn, put) = m.to_scale_rotation_translation();
        Self {
            entity,
            id,
            put,
            turn,
            n: 0,
            crossed: 0,
            last: put,
            still: 0.0,
            moved: false,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Watched {
    entity: u32,
    pub(crate) id: m2_engine::VehicleId,
    /// Where and how it was put.
    put: Vec3,
    turn: Quat,
    /// Steps logged so far.
    n: u32,
    /// Which of [`WATCH_SPEEDS`] it has passed, a bit each.
    crossed: u8,
    /// Where it was last step.
    last: Vec3,
    /// How long it has been still, s, and whether it has moved.
    still: f32,
    moved: bool,
}

/// Puts a vehicle where it stands: false while what it stands on hasn't
/// loaded. A boat on the sea floats on it.
///
/// One a layer placed (`authored`: its `Transform`'s whole turn) is put
/// **as authored**, at `at` turned by `authored`, with no fit to the ground
/// and no drop. From the 360 code: a layer's vehicle is made by the layer
/// loader (0x823E6AB8 -> 0x82408C30 -> its physics creator, 0x823FDB60
/// for a car -> 0x821831B0), its body at the object's own matrix
/// (0x8218CAA8: 0x82185FE0 -> vfunc +0x128) with nothing reading the
/// ground. The layers author them at rest (survey of 1397 state-layer
/// and 35 static cars and tanks: 871 within 5 cm of the wheels' rest on
/// the terrain). It is stepped from add (Xenia parkedcar1). It
/// waits until there is something under it within
/// [`AUTHORED_FLOOR`] (its deck or bridge loaded, not only the terrain far
/// below): invented, the 360 makes it with its layer. Once what is round
/// it has loaded ([`Put::Raised`]) dry ground within [`RAISED_OVER`] will
/// do, and it falls to it.
///
/// One the scripts made or moved (`Pg.Spawn`, [`Put::Given`]) is put
/// **where they said**, upright facing `yaw`, with no fit to the ground
/// and no drop. From the 360 code: `Pg.Spawn` (0x82336B70 -> 0x82336490
/// -> 0x82409B38) makes the object at the given position turned by the
/// yaw alone, nothing reading the ground; the scripts work the height out
/// themselves (14 `MrxSupport.GetSpawnHeight` calls; every vehicle
/// `Pg.Spawn` in the scripts passes a computed place: the `spawncalls`
/// example). A land vehicle waits until any ground under it has loaded
/// (invented: the 360 has its world in; a helicopter is made in the air).
///
/// One with neither ([`Put::Rest`]: a layer's with no authored turn) is
/// put on the ground at `at` facing `yaw`, tilted to the ground under its
/// wheels, and let go [`DROP`] over it: **invented**.
pub(crate) fn place(
    physics: &mut Physics,
    v: &mut ParkedVehicle,
    at: Vec3,
    yaw: f32,
    put: Put,
) -> bool {
    let authored = match put {
        Put::Authored(q) | Put::Raised(q) => Some(q),
        _ => None,
    };
    if let Put::Flown(turn) = put
        && turn.is_finite()
        && v.spec.is_helicopter()
    {
        v.id = Some(physics.add_vehicle_turned(&v.spec, at, turn.normalize()));
        return true;
    }
    // From a little above where the layers put it (so one under a bridge
    // or a gantry stays under it), else from well above.
    let ground = |p: Vec3| {
        [6.0, 30.0].into_iter().find_map(|up| {
            let top = Vec3::new(p.x, at.y + up, p.z);
            physics
                .cast_ray(top, Vec3::NEG_Y, up + 50.0)
                .map(|(d, _)| top.y - d)
        })
    };
    // Level, as deep as it floats, where the seabed is under its keel (or
    // hasn't loaded).
    let float = physics.sea_at(at.x, at.z).filter(|&water| {
        let keel = water - float_depth(&v.spec) + v.spec.hull.0.y;
        v.spec.is_boat() && ground(at).is_none_or(|h| h < keel)
    });
    if let Some(water) = float {
        let at = Vec3::new(at.x, water - float_depth(&v.spec), at.z);
        v.id = Some(physics.add_vehicle_turned(&v.spec, at, Quat::from_rotation_y(yaw)));
        return true;
    }
    // As authored: where its layer put it, turned as it put it.
    if let Some(turn) = authored.filter(|q| q.is_finite() && !v.spec.is_boat()) {
        let floor = physics
            .cast_ray(at + Vec3::Y * 2.0, Vec3::NEG_Y, 2.0 + AUTHORED_FLOOR)
            .is_some();
        // Not into water: what it stands on there is missing.
        let raised = matches!(put, Put::Raised(_))
            && physics
                .cast_ray(at + Vec3::Y * 2.0, Vec3::NEG_Y, 2.0 + RAISED_OVER)
                .map(|(d, _)| at.y + 2.0 - d)
                .is_some_and(|h| physics.water_at(at.x, at.z).is_none_or(|w| h > w));
        if !floor && !raised {
            return false;
        }
        // Stepped from the first step after it is added, then asleep by the
        // 360's check once still ([`Physics::vehicle_asleep`]): Xenia
        // parkedcar1, all six freshly streamed parked cars simulated from
        // add (their springs' first kick, v_y +0.48 to +1.46) and asleep
        // 0.87 to 2.75 s later. Goods, unlike vehicles, are added asleep
        // ([`Physics::add_cargo`]).
        v.id = Some(physics.add_vehicle_turned(&v.spec, at, turn.normalize()));
        return true;
    }
    // As the scripts said: there, upright at its yaw, once any ground
    // under it is in (a helicopter at once).
    if put == Put::Given && !v.spec.is_boat() {
        if !v.spec.is_helicopter() && ground(at).is_none() {
            return false;
        }
        v.id = Some(physics.add_vehicle_turned(&v.spec, at, Quat::from_rotation_y(yaw)));
        return true;
    }
    // (Never where it came out NaN: round 88 lost the start boat, and her
    // with it, to a rest fitted to a boat's no wheels.)
    let rest = v
        .spec
        .rest_on(at, yaw, ground)
        .filter(|r| r.position.is_finite() && r.rotation.is_finite());
    // A wheel over nothing (a quay's edge): level, on the ground under
    // its origin.
    let (at, turn) = match rest {
        Some(r) => (r.position, r.rotation),
        None => {
            let Some(h) = ground(at) else {
                return false;
            };
            (
                Vec3::new(at.x, h + v.spec.ride_height(), at.z),
                Quat::from_rotation_y(yaw),
            )
        }
    };
    v.id = Some(physics.add_vehicle_turned(&v.spec, at + Vec3::Y * DROP, turn));
    true
}

/// The game's own parked vehicles within this many metres of the player
/// are loaded and placed where the layers put them, nearest first, up to
/// [`WORLD_VEHICLES`] at a time; ones she drives away stay.
const VEHICLE_REACH: f32 = 400.0;
const WORLD_VEHICLES: usize = 12;
/// Seconds between looks for vehicles to load.
const VEHICLE_LOOK: f32 = 1.0;

impl Game {
    /// The vehicles' load beds and their collision, looked up once a
    /// model.
    fn look_up_beds(&mut self) {
        let Some(source) = self.scene.source.as_mut() else {
            return;
        };
        for v in &self.scene.vehicles {
            self.beds.entry(v.spec.model).or_insert_with(|| {
                crate::hijack::nodes(source, v.spec.model)
                    .into_iter()
                    .find(|(n, _)| *n == m2_assets::name_hash(BED_NODE))
                    .map(|(_, at)| at)
            });
            if self.beds.get(&v.spec.model).copied().flatten().is_some() {
                self.bed_shapes
                    .entry(v.spec.model)
                    .or_insert_with(|| bed_shape(source, v.spec.model));
            }
        }
    }

    /// What her binoculars' reticle is on: the nearest vehicle or person
    /// along it, not behind the ground or a building
    /// ([`crate::binoculars`]).
    pub fn binocular_focus(&self) -> Option<crate::binoculars::Focus> {
        use crate::binoculars::{Focus, along_ray, faction_texture, marker_texture};
        let world = self.scene.world.as_ref()?;
        let db = &world.index.template_db;
        let camera = self.walking()?.view(60.0, 16.0 / 9.0).view.inverse();
        let (eye, ahead) = (
            camera.w_axis.truncate(),
            -camera.z_axis.truncate().normalize_or_zero(),
        );
        let of_template = |id: Option<u32>| {
            let id = id?;
            let texture = db.faction_markers.get(&id).copied();
            Some(Focus {
                texture: texture.and_then(marker_texture),
                name: db.localized.get(&id).copied(),
            })
        };
        let vehicles = self.scene.vehicles.iter().filter_map(|v| {
            let m = world.physics.vehicle_transform(v.id?)?;
            let (lo, hi) = v.spec.bounds;
            let t = along_ray(eye, ahead, m.transform_point3((lo + hi) * 0.5))?;
            let names = db.names_for(&v.spec.label, v.spec.model);
            let id = names.first().and_then(|n| db.id(n));
            Some((t, of_template(id)?))
        });
        let people = self.scene.people.npcs.iter().filter_map(|n| {
            let t = along_ray(eye, ahead, n.character.position + Vec3::Y)?;
            let kind = self.scene.people.kinds.get(n.kind)?;
            let own = kind.named.then(|| db.id(&kind.role)).flatten();
            let focus = of_template(own).unwrap_or(Focus {
                texture: n.faction.and_then(faction_texture),
                name: None,
            });
            Some((t, focus))
        });
        let (t, focus) = vehicles.chain(people).min_by(|a, b| a.0.total_cmp(&b.0))?;
        // Behind something, more than its own body's length before it:
        // nothing's shown.
        let hit = world.physics.cast_ray(eye, ahead, t);
        hit.is_none_or(|(d, _)| d + 6.0 >= t).then_some(focus)
    }
}

/// Half the diagonal of a vehicle's footprint.
fn footprint_radius(spec: &m2_engine::VehicleSpec) -> f32 {
    let (lo, hi) = spec.bounds;
    (hi.x - lo.x).hypot(hi.z - lo.z) * 0.5
}

/// What the use prompt calls a vehicle: the name the game shows for it,
/// the English string its template's `LocalizedName` keys in `strings`
/// (the `Chopper`'s reads "Chopper"), of the template its label names,
/// else of the first sharing its model that the strings hold
/// ([`Templates::localized_keys`]);
/// without one, its template's name as the template database writes it
/// (`M151 Softtop (V2)`); its label (a texture name, `vz_veh_truck_M151`)
/// only if no template is found. Each label's name is logged once.
fn vehicle_name(
    db: &Templates,
    strings: Option<&m2_assets::StringTable>,
    label: &str,
    model: u32,
) -> String {
    static NAMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let keys = db.localized_keys(label, model);
    let found = keys
        .iter()
        .find_map(|&k| Some((k, strings?.strings.get(&k)?.clone())));
    let key = found.as_ref().map(|f| f.0).or(keys.first().copied());
    let shown = found.map(|f| f.1);
    let name = db
        .names_for(label, model)
        .first()
        .and_then(|n| db.names.get(&db.id(n)?))
        .cloned();
    // Logged once its strings are read, if they ever are.
    if strings.is_some()
        && let Ok(mut named) = NAMED.lock()
        && !named.iter().any(|l| l == label)
    {
        named.push(label.to_owned());
        eprintln!(
            "vehicle: {label} (model {model:08x}) is shown as {shown:?} (string {key:08x?}), \
             its template {name:?}, to get in"
        );
    }
    shown.or(name).unwrap_or_else(|| label.to_owned())
}

/// The game's words for the use key at what lies within reach, by their
/// string table keys (`English.wad`; PC data, 2026-10-10): "Take Ammo",
/// "Equip %s", "Use %s".
const TAKE_AMMO: u32 = 0xbd07_d121;
const EQUIP: u32 = 0xdb58_ae4b;
const USE: u32 = 0x93e3_1c00;

/// The string table key of the name the game shows for template `t` (or,
/// without one, for `or`): its `LocalizedName`.
fn shown_key(db: &Templates, t: u32, or: Option<u32>) -> Option<u32> {
    db.localized
        .get(&t)
        .or_else(|| db.localized.get(&or?))
        .copied()
}

/// What the 360 reads of vehicle `v`'s entrance `entrance` in her reach
/// for its prompt ([`crate::action_prompt::vehicle_action`]): the seat it
/// gives her (before any slide over, as `0x82299D68`), the entrance's
/// `bLadder`, the template's physics, whether it rides on two wheels,
/// and its crew and whether they are hostile to her. `None` where it gives
/// her no seat: the 360 offers nothing there (`Player_PickUseAction`,
/// 0x82432F68), as at the bed of a gun truck whose gunner is aboard, a seat
/// not hijackable. The 360 asks the
/// vehicle's own standing with the players (`0x822F08D0`, below -33);
/// the alpha asks whether its riders' factions fight her.
fn approach(
    db: &Templates,
    people: &crate::npc::People,
    v: &ParkedVehicle,
    entrance: Option<u32>,
) -> Option<crate::action_prompt::Approach> {
    use m2_engine::world::VehicleKind;
    let ride = crate::ride::Ride::of(v);
    let labels = db.vehicle_labels_for(&v.spec.label, v.spec.model);
    let b = crate::ride::board(ride, entrance, crate::ride::car_or_truck(&labels), people)?;
    let seat = b.slid_from.or(b.seat);
    let ladder = entrance
        .and_then(|e| ride.seating?.entrance(e))
        .is_some_and(|e| e.params.ladder);
    // The database's physics component, else what the model was built as.
    let physics = db
        .names_for(&v.spec.label, v.spec.model)
        .iter()
        .find_map(|n| db.get(n)?.vehicle)
        .filter(|k| *k != VehicleKind::Unknown)
        .or(Some(if v.spec.is_helicopter() {
            VehicleKind::Helicopter
        } else if v.spec.is_boat() {
            VehicleKind::Boat
        } else if v.spec.kind == "tank" {
            VehicleKind::Tank
        } else {
            VehicleKind::Car
        }));
    Some(crate::action_prompt::Approach {
        role: ride.role(seat),
        ladder,
        physics,
        bike: v.spec.is_bike(),
        crewed: !v.crew.is_empty(),
        hostile: v
            .crew
            .iter()
            .any(|(_, who)| crate::npc::faction_of(who).is_some_and(|f| people.fights_for(f))),
    })
}

/// The name the game shows for template `t` (or, without one, for `or`):
/// the English string its `LocalizedName` keys; else its template's name.
fn shown_name(
    db: &Templates,
    strings: Option<&m2_assets::StringTable>,
    t: u32,
    or: Option<u32>,
) -> String {
    let localized = |t: u32| strings?.strings.get(db.localized.get(&t)?).cloned();
    localized(t)
        .or_else(|| or.and_then(localized))
        .or_else(|| db.names.get(&t).cloned())
        .unwrap_or_else(|| format!("{t:#x}"))
}

/// Once she has landed after her floor was taken down: the layers' models
/// near her and whether each stands with collision, to see what (if
/// anything) came in its place.
fn log_floor(props: &Props, physics: &Physics, at: Vec3) {
    let mut near: Vec<_> = props
        .shown()
        .filter(|(_, p)| (p.position - at).with_y(0.0).length() < 40.0)
        .map(|(e, p)| {
            let loaded = props.get(e).is_some_and(|(_, l)| l);
            format!(
                "{e:#x} model {:08x} at y {:.1} layer {} loaded {loaded} collision {}{}",
                p.model,
                p.position.y,
                props.layer(e).unwrap_or("-"),
                physics.has_static(m2_engine::physics::StaticKey::Entity(e)),
                if p.wrecked { " wrecked" } else { "" }
            )
        })
        .collect();
    near.sort();
    eprintln!(
        "player: landed at {:.1?} after her floor went; {} layer models within 40 m:",
        at.to_array(),
        near.len()
    );
    for n in near {
        eprintln!("  {n}");
    }
}

/// Whether a vehicle of `kind` named `label` whose bank holds no horn is
/// heard with the lorry's (tracked ones, lorries, buses, the APCs), not
/// the car's (invented: which spare horn the game gives such a vehicle,
/// if any, is not in the data).
pub fn heavy_horn(kind: &str, label: &str, tracked: bool) -> bool {
    let key = format!("{kind} {label}").to_lowercase();
    tracked
        || [
            "truck", "lorry", "bus", "semi", "apc", "lav", "stryker", "tank",
        ]
        .iter()
        .any(|w| key.contains(w))
}

/// Whether someone sits in the driver's seat of a crew.
/// Whether getting into a vehicle whose template's physics is `kind`
/// earns her vehicle remark ([`combat::Remark::Vehicle`]): her lines for
/// it are about taking someone's car (`jennifer_cues`), so only a car she
/// got into herself. Not a boat, tank or helicopter, nor a seat the
/// scripts put her in (playtest 8: seated in the start's speedboat, she
/// called it a nice car).
pub fn car_remark(kind: Option<m2_engine::world::VehicleKind>, scripts_seated: bool) -> bool {
    !scripts_seated && kind == Some(m2_engine::world::VehicleKind::Car)
}

impl Game {
    /// Whether her getting into the vehicle she now drives earns her
    /// vehicle remark: a car she got into herself ([`car_remark`]), whose
    /// rider she pulled out through a door ([`Game::robbed`]).
    ///
    /// From the 360 code: she says a `Hijack` line only where 0x8229F440
    /// starts to open the door of a seat someone sits in (the post at
    /// 0x8229F65C; not for an action hijack, 0x822A3098). An empty vehicle
    /// posts nothing. Before, any car she got into did.
    pub fn car_remark_due(&self) -> bool {
        let driving = self.scene.player.as_ref().and_then(|p| p.driving);
        let robbed = driving.is_some() && driving == self.robbed;
        let kind = self
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.scene.vehicles.get(i))
            .zip(self.scene.world.as_ref())
            .and_then(|(v, w)| w.index.template_db.get(&v.spec.label)?.vehicle);
        let due = car_remark(kind, self.scripts_seated) && robbed;
        eprintln!(
            "voice: the player is in a vehicle ({kind:?}), {}: {}",
            if robbed {
                "its rider pulled out through a door"
            } else {
                "nobody pulled out through a door"
            },
            if due {
                "a line may be said"
            } else {
                "no line is due"
            }
        );
        due
    }
}

fn has_driver(crew: &[(String, String)]) -> bool {
    crew.iter()
        .any(|(seat, _)| seat.to_ascii_lowercase().contains("driver"))
}

/// The point the crosshair is on: in a vehicle's seat (`seat`) that fires
/// a weapon ([`ParkedVehicle::seat_fires`]), the vehicle no wreck; at the
/// emplaced gun she mans; or on foot with her weapons in hand.
///
/// From the 360 code: in a seat only the seat's weapon counts, so the
/// driver of a gun jeep has none (0x8234F338, 0x8228EAE8), and with no weapon in hand the reticle is told the type
/// `None` (0x8234F458), which the HUD's script hides it on;
/// `Human.DisableWeapons` (0x823252E0) leaves her none. The scripts'
/// `Player.SetAimMode` (0x8233FEE0) stores a flag only the on-foot input was
/// found to read, for a movement message (0x82436030, 0x82436308).
/// Inferred from that: it does not come into the reticle.
fn crosshair_point(
    physics: &Physics,
    people: &crate::npc::People,
    vehicles: &[ParkedVehicle],
    (p, seat): (&Player, usize),
    on_foot: bool,
    manned: Option<&combat::Manned>,
) -> Option<Vec3> {
    if let (None, Some(m), true) = (p.driving, manned, on_foot) {
        return Some(Combat::manned_aim_point(physics, people, p, m));
    }
    match p.driving {
        Some(i) => vehicles
            .get(i)
            .filter(|v| v.seat_fires(seat) && !v.wrecked)
            .map(|v| Combat::aim_point(physics, people, p, v.id)),
        None if on_foot && p.landed && !p.holstered => {
            Some(Combat::aim_point(physics, people, p, None))
        }
        None => None,
    }
}

/// The log's line on the guns of the vehicle she sits in, the first time
/// for its model and label (`told`): variants share a model, so a soft-top
/// is told of apart from the gun jeep.
fn first_seat_line(
    told: &mut std::collections::HashSet<(u32, String)>,
    db: &m2_engine::Templates,
    spec: &m2_engine::VehicleSpec,
) -> Option<String> {
    told.insert((spec.model, spec.label.clone()))
        .then(|| db.arming_report(spec))
}

/// She gets into `v`'s driver's seat: whoever drove it is put out (its
/// crew forgets them: playtest 4, no car could be taken from traffic).
/// The templates of those put out.
fn take_seat(v: &mut ParkedVehicle) -> Vec<String> {
    let out = crate::ride::empty_seats(&mut v.crew, &[None]);
    if !out.is_empty() {
        eprintln!("hijack: she takes the {} from its driver", v.spec.label);
    }
    out
}

impl Game {
    /// Her vehicle disguise ([`crate::disguise`]) for `dt` seconds, after
    /// the people's [`step`](Self::step): `faction`, the one of the vehicle
    /// she drives, and `enabled`, whether disguises are on, as the scripts
    /// have it, and her `honks` since the last. What is left of it and
    /// whether it holds, and what the scripts are to hear.
    pub fn step_disguise(
        &mut self,
        enabled: bool,
        faction: Option<&'static str>,
        honks: u32,
        dt: f32,
    ) -> (
        Option<(f32, bool)>,
        Vec<m2_engine::vehicle_disguise::DisguiseEvent>,
    ) {
        let riding = self.scene.player.as_ref().and_then(|p| p.driving);
        let car = riding.and_then(|i| self.scene.vehicles.get(i));
        let scale = car.and_then(|v| v.spec.tuning.disguise);
        // Shots from her vehicle since the last tick (0x822FA410).
        let shots = car.map(|v| v.fired + v.mg_fired);
        let fired = match (riding, shots, self.disguise_shots) {
            (Some(i), Some(n), Some((j, before))) => i == j && n > before,
            _ => false,
        };
        self.disguise_shots = riding.zip(shots);
        let words = car.map(|v| vehicle_words(&v.spec.kind, v.spec.mass));
        // The vehicle she rides hit someone, anyone, for at least 1: the
        // 360 gives away the disguise of every player riding it
        // (0x824203F0 → 0x82445938 → 0x824457F8).
        let ran_over = riding.is_some_and(|i| self.vehicles_hit_someone.contains(&i));
        self.vehicles_hit_someone.clear();
        let mut tick = crate::disguise::Tick {
            enabled,
            vehicle: riding,
            faction,
            scale,
            honks,
            ai_rider: !self.scene.people.aboard().is_empty(),
            hit: ran_over,
            fired,
            ..Default::default()
        };
        self.disguise.watch(
            &mut self.scene.people,
            &mut tick,
            &words.unwrap_or_default(),
        );
        let out = self.disguise.update(tick, dt);
        self.scene.people.set_disguise(self.disguise.holds());
        out
    }
}

/// The chatter words true of a vehicle of catalogue kind `kind` and mass
/// `mass` (`Chatter_TargetMatches` by its class, [`m2_engine::chatter_lines`]):
/// `Vehicle` and its class's word; `Truck` for a car over 3,000 kg.
pub(crate) fn vehicle_words(kind: &str, mass: f32) -> Vec<u32> {
    use m2_engine::chatter_lines::TargetWord;
    let class = match kind {
        "tank" => Some(TargetWord::Tank),
        "apc" => Some(TargetWord::Apc),
        m2_engine::vehicle::BOAT => Some(TargetWord::Boat),
        m2_engine::vehicle::HELICOPTER => Some(TargetWord::Helicopter),
        "bike" | "motorcycle" => Some(TargetWord::Motorcycle),
        "plane" => Some(TargetWord::Plane),
        _ => Some(TargetWord::Car),
    };
    let mut words = vec![TargetWord::Vehicle.hash()];
    words.extend(class.map(TargetWord::hash));
    if class == Some(TargetWord::Car) && mass > 3000.0 {
        words.push(TargetWord::Truck.hash());
    }
    words
}

/// The gun a person of template `id` drops on dying, as a pickup.
///
/// From the 360 code: entering `Die`, `DieAnimatedRagdoll` or `Dead`, in
/// whatever stance, so in a seat as well as on foot, a person who is no
/// player drops the primary weapon of their inventory and nothing else of
/// it (`WeaponUser_OnState` 0x82280FF8, 0x8228F170;
/// [`m2_engine::tuning::primaries`]). It is only to be taken up if its
/// template has a `Pickup` record.
fn gun_dropped(templates: &m2_engine::world::Templates, id: u32) -> Option<crate::flights::Leaves> {
    crate::mission::pickup(templates, *templates.primaries.get(&id)?)
}

/// Those put out of vehicle `v`'s (`vehicles[i]`) seats (`out`, by
/// template and its own model) stand by its door, in the looks they had
/// seated, and fight her or run from her (at `her`;
/// [`crate::npc::People::put_out`]): in playtest 6 the driver she took a car
/// from was gone.
fn put_out(
    people: &mut crate::npc::People,
    riders: &[crate::hijack::Rider],
    v: &ParkedVehicle,
    physics: &Physics,
    i: usize,
    out: Vec<(String, Option<u32>)>,
    her: Vec3,
) {
    let Some(at) =
        v.id.and_then(|id| physics.vehicle_transform(id))
            .filter(|at| at.is_finite())
    else {
        return;
    };
    let door = door_out(at, &v.spec) + Vec3::Y * 0.5;
    // The first put out says so (0x822A39E8).
    let mut first_said = false;
    for (who, model) in out {
        let kind = people.rider_kind(&who, model);
        let outfit = riders
            .iter()
            .find(|r| r.prop.is_none() && r.vehicle == i && Some(r.kind) == kind)
            .map(|r| r.outfit.clone());
        let stood = people.put_out(&who, model, outfit, door, her);
        if stood && let Some(n) = people.npcs.last_mut() {
            n.out_of = v.spot.map(|s| s.0);
        }
        if stood && !first_said {
            first_said = true;
            people.say_hijacked(people.npcs.len() - 1);
        }
        eprintln!(
            "hijack: {who} put out at {:.1?}: {}",
            door.to_array(),
            if stood {
                "stands there"
            } else {
                "their kind isn't in: not drawn"
            }
        );
    }
}

/// The crew of the vehicle just destroyed (`v`, in slot `i` of the
/// scene's) die outside it, each at their seat's exit, and its seats
/// empty; those the scripts sat in one (`script_seats`) are the mission's,
/// and `her_seat` is hers.
/// Where each fell and their template, for what they leave
/// ([`crate::scene::Scene::seat_deaths`]).
///
/// From the 360 code: a destroyed vehicle's riders, whatever their seat,
/// are taken out of it, set at its exit (0x822A5D98, 0x822A1280), and
/// killed there. Inferred: out of the seat, they die and leave things as
/// anyone on foot does.
fn crew_dies_outside(
    people: &mut crate::npc::People,
    riders: &[crate::hijack::Rider],
    (i, v): (usize, &mut ParkedVehicle),
    world: &World,
    (script_seats, her_seat): (&HashSet<(u32, u32)>, Option<u32>),
) -> Vec<(Vec3, String, bool)> {
    use crate::flights::{Seated, exit_point};
    let Some(at) =
        v.id.and_then(|id| world.physics.vehicle_transform(id))
            .filter(|at| at.is_finite())
    else {
        return Vec::new();
    };
    let ahead = at.transform_vector3(Vec3::Z);
    let facing = ahead.x.atan2(ahead.z);
    let mut deaths = Vec::new();
    for (seat, who) in std::mem::take(&mut v.crew) {
        let hash = crate::hijack::seat_hash(&seat);
        let scripts = v.guid.is_some_and(|g| script_seats.contains(&(g, hash)));
        if scripts || her_seat == Some(hash) {
            v.crew.push((seat, who));
            continue;
        }
        let exit = exit_point(Some(&v.spec), at, Seated::Seat(hash));
        let exit = above_ground(&world.physics, exit);
        let model = world.index.template_db.get(&who).and_then(|t| t.model);
        let kind = people.rider_kind(&who, model);
        let outfit = riders
            .iter()
            .find(|r| r.prop.is_none() && r.vehicle == i && r.seat == hash && Some(r.kind) == kind)
            .map(|r| r.outfit.clone());
        let body = people.fall_dead(
            &who,
            model,
            outfit,
            (exit, facing),
            (Vec::new(), Vec3::ZERO),
        );
        eprintln!(
            "rider: vehicle {i} is destroyed: its {seat}'s {who} dies outside at {exit:.1} (body \
             {body})"
        );
        deaths.push((exit, who, false));
    }
    deaths
}

/// Whether vehicle `spec` can be got into at all: not one whose template
/// has seats but no `Entrance`.
///
/// From the 360 code (0x82440F30): the use key looks through the vehicles'
/// entrances, so a vehicle without any is never offered. From samples: 11
/// of the 959 vehicle templates have none: the trailers (Fuel, Box,
/// Flatbed, Opentop, Civ Fueltrailer), two emplaced guns (manned by their
/// own path), a table and a fence. A trailer's catalogue kind is refused
/// without a template too (invented: that kind has no seat to read then).
pub(crate) fn can_get_into(spec: &VehicleSpec) -> bool {
    spec.kind != "trailer"
        && !spec
            .seating
            .as_deref()
            .is_some_and(|s| s.entrances.is_empty())
}

/// Where [`entrance_pick`] numbers the ladder ends it picks from.
const LADDER: usize = usize::MAX / 2;
/// The number [`entrance_pick`] gives an emplaced gun's entrance.
const EMPLACED: usize = usize::MAX / 4;

/// The vehicle she gets into at a press of the use key, and the entrance
/// she gets in by (`None` for a vehicle without entrance data), as the 360
/// does ([`m2_engine::seats`]): of the entrances in front of the camera
/// within their `UseDistance` + 1 m of her, the nearest, sticking to
/// `last`, the vehicle she last got into. A vehicle without entrance
/// data is reached at its door marker (or hull) within [`REACH`]
/// (Invented stand-in, the beta's rule).
///
/// The ladder ends gathered (`ladders`) are in the same list after the
/// vehicles' entrances (0x82440F30 gathers both): one picked is
/// [`LADDER`] + its index.
fn entrance_pick(
    physics: &Physics,
    vehicles: &[ParkedVehicle],
    rules: (&HashSet<u32>, &HashSet<u32>),
    player: &Player,
    last: Option<usize>,
    ladders: &[crate::ladders::Reach],
    gun: Option<m2_engine::seats::Candidate>,
) -> Option<(usize, Option<u32>)> {
    use m2_engine::seats::{self, Candidate};
    let her = player.character.position;
    let (eye, aim) = (player.eye(), player.camera_forward());
    let mut found: Vec<(Candidate, Option<u32>)> = Vec::new();
    for (i, v) in usable(vehicles, rules) {
        let Some(at) = v.id.and_then(|id| physics.vehicle_transform(id)) else {
            continue;
        };
        let upright = at.transform_vector3(Vec3::Y).normalize_or_zero().y >= seats::UPRIGHT_MIN_Y;
        if v.spec.entrances.is_empty() {
            let d = reach_of(at, &v.spec, her);
            if d <= REACH {
                let c = Candidate {
                    vehicle: i,
                    distance_sq: d * d,
                    use_distance: REACH,
                    upright,
                    offered: true,
                };
                found.push((c, None));
            }
            continue;
        }
        for &(e, local) in &v.spec.entrances {
            let place = at.transform_point3(local);
            let p = e.params;
            // Swimming, a boat's long-search entrances from afar.
            let pad = seats::search_pad(&p, player.swimming(), afloat(physics, v, at));
            if seats::in_search(her, eye, aim, place, p.use_distance, pad) {
                let c = Candidate {
                    vehicle: i,
                    distance_sq: her.distance_squared(place),
                    use_distance: p.use_distance,
                    upright,
                    // The scripts' `Vehicle.Usable` stays the alpha's rule
                    // ([`usable`]); ladders' seat paths are not checked.
                    offered: seats::offered(&p, true),
                };
                found.push((c, Some(e.name)));
            }
        }
    }
    for (j, r) in ladders.iter().enumerate() {
        let c = Candidate {
            vehicle: LADDER + j,
            distance_sq: r.distance_sq,
            use_distance: r.use_distance,
            upright: true,
            offered: true,
        };
        found.push((c, None));
    }
    // An emplaced gun's entrance, its vehicle [`EMPLACED`].
    found.extend(gun.map(|c| (c, None)));
    found.truncate(seats::LIST_CAP);
    let cands: Vec<Candidate> = found.iter().map(|(c, _)| *c).collect();
    let k = seats::pick(&cands, last)?;
    Some((found[k].0.vehicle, found[k].1))
}

/// The markers over the entrances near her, standing at `her` on foot
/// ([`crate::entrance_marker`]): of each vehicle she may get into within
/// [`NEAR_VEHICLE`](crate::entrance_marker::NEAR_VEHICLE), each entrance
/// offered for plain entry within the markers' reach that gives her a
/// seat ([`crate::ride::board`]'s first seat, before any slide over: the
/// 360 marks the seat 0x82299D68 gives).
fn entrance_markers(
    physics: &Physics,
    db: &Templates,
    scene: &Scene,
    rules: (&HashSet<u32>, &HashSet<u32>),
    (her, reach): (Vec3, f32),
) -> Vec<crate::entrance_marker::EntranceMarker> {
    use crate::entrance_marker::{EntranceMarker, LIFT, NEAR_VEHICLE};
    let mut out = Vec::new();
    for (_, v) in usable(&scene.vehicles, rules) {
        let Some(at) = v.id.and_then(|id| physics.vehicle_transform(id)) else {
            continue;
        };
        if at.w_axis.truncate().distance_squared(her) >= NEAR_VEHICLE * NEAR_VEHICLE {
            continue;
        }
        let labels = db.vehicle_labels_for(&v.spec.label, v.spec.model);
        for &(e, local) in &v.spec.entrances {
            let place = at.transform_point3(local);
            if e.params.use_distance <= 0.0
                || !m2_engine::seats::offered(&e.params, true)
                || place.distance_squared(her) >= reach * reach
            {
                continue;
            }
            let Some(b) = crate::ride::board(
                crate::ride::Ride::of(v),
                Some(e.name),
                crate::ride::car_or_truck(&labels),
                &scene.people,
            ) else {
                continue;
            };
            // The seat the entrance gives, not the one she slides to.
            let seat = b.slid_from.or(b.seat);
            out.push(EntranceMarker {
                at: place + Vec3::Y * LIFT,
                role: crate::ride::Ride::of(v).role(seat),
            });
        }
    }
    out
}

/// Logs her getting into `v` by `entrance`: how far she stood from it and
/// the seat [`crate::ride::board`] gave her (`None`: no way in).
fn log_entry(
    physics: &Physics,
    v: &ParkedVehicle,
    player: &Player,
    entrance: Option<u32>,
    boarding: Option<&crate::ride::Boarding>,
) {
    let Some(at) = v.id.and_then(|id| physics.vehicle_transform(id)) else {
        return;
    };
    match boarding {
        Some(b) => eprintln!(
            "seat: in the {}: {:x?} ({:?}){}{}",
            v.spec.label,
            b.seat,
            b.role,
            b.slid_from
                .map_or(String::new(), |f| format!(", slid over from {f:08x}")),
            b.stayed.map_or(String::new(), |w| format!(", stays: {w}"))
        ),
        None => eprintln!(
            "seat: the {}'s entrance gives her no seat: {}",
            v.spec.label,
            crate::ride::no_seat(crate::ride::Ride::of(v), entrance)
        ),
    }
    let her = at.inverse().transform_point3(player.character.position);
    let Some(e) = entrance else {
        eprintln!(
            "enter: {} by its door marker (no entrance data), her local {:.2?}",
            v.spec.label,
            her.to_array()
        );
        return;
    };
    let place = v.spec.entrance_at(e).unwrap_or(Vec3::ZERO);
    let ud = v
        .spec
        .entrances
        .iter()
        .find(|(x, _)| x.name == e)
        .map_or(0.0, |(x, _)| x.params.use_distance);
    eprintln!(
        "enter: {} by entrance {e:#010x} at local {:.2?} (UseDistance {ud}), her local {:.2?}, \
         {:.2} m",
        v.spec.label,
        place.to_array(),
        her.to_array(),
        her.distance(place),
    );
}

/// Her distance from vehicle `spec` standing at `at`: from its door marker,
/// else its hull.
fn reach_of(at: Mat4, spec: &VehicleSpec, her: Vec3) -> f32 {
    let local = at.inverse() * her.extend(1.0);
    let (lo, hi) = spec.bounds;
    match spec.door {
        Some(door) => (local.xyz() - door).length(),
        None => (local.xyz().clamp(lo, hi) - local.xyz()).length(),
    }
}

/// The vehicles she may get into, with their indices: not wrecked, with a
/// seat, and not kept by the scripts or an action hijack while crewed.
fn usable<'a>(
    vehicles: &'a [ParkedVehicle],
    (hijack_only, unusable): (&'a HashSet<u32>, &'a HashSet<u32>),
) -> impl Iterator<Item = (usize, &'a ParkedVehicle)> + 'a {
    vehicles
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.wrecked && can_get_into(&v.spec))
        // Crewed, one with an action hijack is taken only by it (playtest
        // 5: the villa's tank, whose scripts make it usable by the hijack
        // alone, `Vehicle.Usable(tank, false)`, was got into at a press).
        .filter(|(_, v)| !(hijack_only.contains(&v.spec.model) && has_driver(&v.crew)))
        // Kept by the scripts for themselves (`Vehicle.Usable(v, false)`)
        // while crewed: an empty one is still got into (ChiCon009's ZBD2000
        // and ChiCon008's race tank, the only `Usable(false)` vehicles in
        // the runs, are both made so and then to be got into; the villa's
        // crewed tank is the hijack's alone). From those samples; the 360
        // code not checked.
        .filter(|(_, v)| !(v.guid.is_some_and(|g| unusable.contains(&g)) && has_driver(&v.crew)))
}

/// The vehicle nearest her within `reach` metres of its door marker (or its
/// hull, for those without one): `--drive`'s pick, at any distance. One
/// with someone in the driver's seat is taken from them ([`take_seat`]).
fn nearest(
    physics: &Physics,
    vehicles: &[ParkedVehicle],
    rules: (&HashSet<u32>, &HashSet<u32>),
    player: &Player,
    reach: f32,
) -> Option<usize> {
    let p = player.character.position;
    usable(vehicles, rules)
        .filter_map(|(i, v)| {
            let d = reach_of(physics.vehicle_transform(v.id?)?, &v.spec, p);
            (d <= reach).then_some((i, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Where she steps out of a vehicle standing at `at`: on the driver's
/// side, beside the hull.
fn door_out(at: Mat4, spec: &VehicleSpec) -> Vec3 {
    let (lo, hi) = spec.bounds;
    let door = spec
        .door
        .unwrap_or(Vec3::new(lo.x, 0.0, (lo.z + hi.z) * 0.5));
    let x = if door.x < (lo.x + hi.x) * 0.5 {
        lo.x - 0.8
    } else {
        hi.x + 0.8
    };
    at.transform_point3(Vec3::new(x, 0.0, door.z))
}

/// Whether she can get out of `v` where it is on her feet: not from a boat
/// over water
/// deeper than she can stand in ([`WADE`]); the autoplay waits for it
/// (the player may get out anywhere, and swims).
/// How high `v` is, as the 360's helicopter physics keeps it and the
/// bail-out prompt reads it (0x8242FA70: the lesser of its +0x158 and
/// +0x160): its height over the ground or the water under it, whichever
/// is higher (+0x158, 0x82194CC0), or the way down to the first thing
/// under it within [`HEIGHT_RAY`] if less (+0x160, 0x8218C7A0; nothing
/// in reach counts as no limit). `None` with `v` not in the world.
/// Inferred: the ground under it is the first fixed thing (the 360 asks
/// the terrain).
fn height_above(physics: &Physics, v: &ParkedVehicle) -> Option<f32> {
    let id = v.id?;
    let at = physics.vehicle_transform(id)?.w_axis.truncate();
    Some(heli_height(
        physics
            .cast_ray_fixed(at, Vec3::NEG_Y, GROUND_PROBE)
            .map(|(d, _)| at.y - d),
        physics.sea_at(at.x, at.z),
        at.y,
        physics
            .cast_ray_past(at, Vec3::NEG_Y, HEIGHT_RAY, id)
            .map(|(d, _)| d),
    ))
}

/// The helicopter's height from what lies under it at `y`: the `ground`
/// and `water` heights there (if any) and the `ray`'s way down (if it met
/// something): the lesser of `y` over the higher of the two surfaces and
/// the ray's.
fn heli_height(ground: Option<f32>, water: Option<f32>, y: f32, ray: Option<f32>) -> f32 {
    let surface = match (ground, water) {
        (Some(g), Some(w)) => g.max(w),
        (g, w) => g.or(w).unwrap_or(-GROUND_PROBE),
    };
    (y - surface).min(ray.unwrap_or(f32::MAX))
}

/// How far down the helicopter's ray looks, metres (0x8218C7A0:
/// 0x820BB204).
const HEIGHT_RAY: f32 = 20.0;
/// How far down the ground is looked for; nothing found, it is taken
/// this far down (the 360's ground probe, 0x82194CC0: 0x820F8D18).
const GROUND_PROBE: f32 = 4096.0;

/// Where vehicle `v`'s entrance `entrance` is, world space (its middle
/// without one); `None` with `v` not in the world.
fn entrance_place(physics: &Physics, v: &ParkedVehicle, entrance: Option<u32>) -> Option<Vec3> {
    let at = physics.vehicle_transform(v.id?)?;
    Some(
        entrance
            .and_then(|e| v.spec.entrance_at(e))
            .map_or(at.w_axis.truncate(), |l| at.transform_point3(l)),
    )
}

pub(crate) fn can_get_out(physics: &Physics, v: &ParkedVehicle) -> bool {
    let Some(id) = v.id.filter(|_| v.spec.is_boat()) else {
        return true;
    };
    let Some(at) = physics.vehicle_transform(id) else {
        return true;
    };
    let out = door_out(at, &v.spec);
    let Some(water) = physics.sea_at(out.x, out.z) else {
        return true;
    };
    let top = Vec3::new(out.x, water + 2.0, out.z);
    physics
        .cast_ray_past(top, Vec3::NEG_Y, 2.0 + WADE, id)
        .is_some()
}

/// The deepest water she gets out of a boat into, metres: chest deep.
const WADE: f32 = 1.4;

/// How and where she gets out of `v`, standing at `at` and moving at
/// `velocity`, from seat `her_seat` (its `SeatLink` name; `None`, the
/// driver's) ([`m2_engine::seats::exit_kind`]),
/// and where she lands, world space: the hardpoint of the seat's exit
/// entrance at the hull's height (0x822A1B70 puts a ditching rider there;
/// Invented for the animated exit, whose clip is not played), or beside
/// the vehicle at the clear point search's first place she fits when the
/// way there is blocked ([`clear_point_indexed`], 0x822A13D0), or beside
/// the hull by the door when the hardpoint lies within the hull (a
/// boat's driver gets out at the seat itself).
/// Her seat in `v` (its `SeatLink` name `her_seat`; `None`, the
/// driver's), as [`exit_plan`] finds it.
fn her_seat_of(v: &ParkedVehicle, her_seat: Option<u32>) -> Option<&m2_engine::seats::Seat> {
    let seating = v.spec.seating.as_deref()?;
    let index = her_seat
        .and_then(|n| seating.seat(n))
        .or_else(|| seating.driver())?;
    seating.seats.get(index)
}

fn exit_plan(
    physics: &Physics,
    v: &ParkedVehicle,
    her_seat: Option<u32>,
    at: Mat4,
    velocity: Vec3,
) -> (m2_engine::seats::ExitKind, Vec3) {
    use m2_engine::seats::{self, ExitKind};
    let seating = v.spec.seating.as_deref();
    // Her seat, else the driver's.
    let index = seating.and_then(|s| her_seat.and_then(|n| s.seat(n)).or_else(|| s.driver()));
    let seat = seating.zip(index).map(|(s, i)| &s.seats[i]);
    let exit = seating.zip(index).and_then(|(s, i)| s.exit_of(i));
    let (place, blocked) = exit_way(physics, v, her_seat, at);
    let up_y = at.transform_vector3(Vec3::Y).normalize_or_zero().y;
    // A helicopter (its physics kind 4) whose ground time is 0.5 s or
    // less, its +0x140 object's +0x4C, ditches (0x822A2B60), the ground
    // time as the pilot's mind reads it ([`Physics::helicopter_airborne`]).
    let jolt = v.id.map_or(0.0, |id| physics.vehicle_jolt(id));
    let airborne =
        v.id.and_then(|id| physics.helicopter_airborne(id))
            .unwrap_or(false);
    let kind = seats::exit_kind(
        seat,
        exit.map(|e| &e.params),
        velocity.length(),
        jolt,
        airborne,
        up_y,
        blocked,
    );
    let place = match (kind, place) {
        // Her way out blocked: the clear point search's first place she
        // fits (0x822A13D0 -> 0x8239F440); none, beside the hull by the
        // door (the alpha's own).
        (ExitKind::Snap, _) => clear_point(physics, v, at).unwrap_or_else(|| door_out(at, &v.spec)),
        // Crawled out of, the search's place whatever her door
        // (0x822A1A28).
        (ExitKind::Crawl, door) => crawl_way(physics, v, at)
            .map(|w| w.to)
            .or(door)
            .unwrap_or_else(|| door_out(at, &v.spec)),
        (_, None) => door_out(at, &v.spec),
        (_, Some(p)) => p,
    };
    // A place under the terrain (a car sunk on its side) is not clear
    // (0x8229A8D8 from 0x822A2648): the clear point search's instead.
    let under = m2_engine::seats::under_terrain(place.y, physics.terrain_height(place.x, place.z));
    let place = if under {
        clear_point(physics, v, at).unwrap_or(place)
    } else {
        place
    };
    (kind, above_ground(physics, place))
}

/// Her way crawling out of `v`, standing at `at`: from the ground under
/// its middle to the clear point search's place (0x822A1A28 ->
/// 0x8239F440 -> 0x8239ECB0), `None` when the search finds none.
///
/// From the 360 code, the search as its instructions have it. Each of the
/// eight places ([`m2_engine::seats::clear_points`]) is swept to with her
/// capsule ([`EXIT_CAPSULE`]) past the vehicle and cut short where that
/// meets something; then swept back from. The sweep back must meet the
/// vehicle first, at least [`m2_engine::seats::CLEAR_GAP`] on, and she is
/// left that far from its hull (meeting nothing, at its middle). The
/// place goes up onto terrain over it and down onto the ground within
/// [`m2_engine::seats::CLEAR_DROP`], and is refused when too steep
/// ([`m2_engine::seats::too_steep`]). Not ported: a place that failed is
/// passed over for 1.5 s (asked once, it makes no difference). Inferred:
/// the vehicle's radius is half its box's diagonal, and the ground is
/// what stands fixed.
fn crawl_way(physics: &Physics, v: &ParkedVehicle, at: Mat4) -> Option<m2_engine::seats::Crawl> {
    use m2_engine::seats::{self, CLEAR_DROP, CLEAR_GAP, Crawl, SPOT_RISE};
    let id = v.id?;
    let down = |p: Vec3| {
        physics
            .cast_ray_fixed(p, Vec3::NEG_Y, CLEAR_DROP)
            .map_or(p, |(d, _)| p.with_y(p.y - d))
    };
    let (lo, hi) = v.spec.bounds;
    let middle = down(at.transform_point3((lo + hi) * 0.5));
    let ahead = at.transform_vector3(Vec3::Z);
    let yaw = ahead.x.atan2(ahead.z);
    let (r, low, high) = EXIT_CAPSULE;
    seats::clear_points(middle, yaw, (hi - lo).length() * 0.5)
        .into_iter()
        .find_map(|q| {
            let out = physics.capsule_sweep(middle, q, r, (low, high), Some(id));
            let q = match out {
                Some((f, _)) if f <= 1e-4 => return None,
                Some((f, _)) => middle.lerp(q, f),
                None => q,
            };
            let place = match physics.capsule_sweep(q, middle, r, (low, high), None) {
                None => middle,
                Some((f, hit)) => {
                    let on = q.distance(middle) * f;
                    if hit != Some(id) || on < CLEAR_GAP {
                        return None;
                    }
                    q + (middle - q).normalize_or_zero() * (on - CLEAR_GAP)
                }
            };
            let terrain = physics.terrain_height(place.x, place.z);
            let y = seats::lifted(place.y, terrain);
            // Lifted, she is on the terrain; else the ground from just
            // over the place.
            let place = if y == place.y {
                down(place + Vec3::Y * SPOT_RISE)
            } else {
                place.with_y(y)
            };
            (!seats::too_steep(middle, place)).then(|| Crawl::new(middle, place))
        })
}

/// Her way out of `v` when she crawls out of it (the exit kind `Crawl`,
/// [`exit_plan`]).
fn crawl_exit(
    physics: &Physics,
    v: &ParkedVehicle,
    seat: Option<u32>,
) -> Option<m2_engine::seats::Crawl> {
    let at = physics
        .vehicle_transform(v.id?)
        .filter(|at| at.is_finite())?;
    let (kind, _) = exit_plan(physics, v, seat, at, physics.vehicle_velocity(v.id?));
    (kind == m2_engine::seats::ExitKind::Crawl)
        .then(|| crawl_way(physics, v, at))
        .flatten()
}

/// `place` lifted onto the terrain when it is under it
/// ([`m2_engine::seats::lifted`], the clear point search 0x8239F440).
pub(crate) fn above_ground(physics: &Physics, place: Vec3) -> Vec3 {
    place.with_y(m2_engine::seats::lifted(
        place.y,
        physics.terrain_height(place.x, place.z),
    ))
}

/// How far over the ground under it an exit's `place` is (below 0: the
/// ground is over it), looked for from [`m2_engine::seats::SPOT_RISE`]
/// over it, as the clear point search (0x8239F440) casts down from there:
/// from the place itself, the ground just over it was never met.
fn over_ground(physics: &Physics, place: Vec3) -> Option<f32> {
    use m2_engine::seats::{GROUND_REACH, SPOT_RISE};
    physics
        .cast_ray_fixed(
            place + Vec3::Y * SPOT_RISE,
            Vec3::NEG_Y,
            GROUND_REACH + SPOT_RISE,
        )
        .map(|(d, _)| d - SPOT_RISE)
}

/// The clear point search (0x8239F440, from 0x822A13D0): the first of
/// [`m2_engine::seats::clear_points`] round `v` (standing at `at`) where
/// she fits, at the hull's height. From the 360 code but for the fit:
/// here a clear ray from the vehicle's middle at 1.2 m to the place
/// (inferred; the 360 tests her capsule there). The index it took with it.
/// A place under the terrain goes up onto it ([`above_ground`]).
pub(crate) fn clear_point_indexed(
    physics: &Physics,
    v: &ParkedVehicle,
    at: Mat4,
) -> Option<(usize, Vec3)> {
    let id = v.id?;
    let (lo, hi) = v.spec.bounds;
    let centre = at.transform_point3((lo + hi) * 0.5);
    let base = at.transform_point3(Vec3::ZERO).y;
    let ahead = at.transform_vector3(Vec3::Z);
    let yaw = ahead.x.atan2(ahead.z);
    let from = centre.with_y(base + 1.2);
    m2_engine::seats::clear_points(centre, yaw, (hi - lo).length() * 0.5)
        .into_iter()
        .enumerate()
        .find(|(_, q)| {
            let way = q.with_y(from.y) - from;
            physics.cast_ray_past(from, way, way.length(), id).is_none()
        })
        .map(|(k, q)| (k, above_ground(physics, q.with_y(base))))
}

/// Whether someone standing at `place` (world space, feet) by `v`, which
/// stands at `at`, is on or in it: the ground looked for from
/// [`m2_engine::seats::SPOT_RISE`] over their feet is `v` itself. The 360
/// tests the spot she is at with the vehicle left out and then what the
/// ground under it is (0x8229A8D8). The model's box alone won't do: a
/// helicopter's takes in its rotor, so all the ground under the blades
/// counted (play of 2026-12-24: out of the Alouette III she was put 7.5 m
/// from it).
pub(crate) fn on_vehicle(physics: &Physics, v: &ParkedVehicle, at: Mat4, place: Vec3) -> bool {
    use m2_engine::seats::SPOT_RISE;
    let local = at.inverse().transform_point3(place);
    let (lo, hi) = v.spec.bounds;
    if !(lo.x..=hi.x).contains(&local.x) || !(lo.z..=hi.z).contains(&local.z) {
        return false;
    }
    let Some(id) = v.id else {
        return true;
    };
    physics
        .cast_ray_vehicle(
            place + Vec3::Y * SPOT_RISE,
            Vec3::NEG_Y,
            SPOT_RISE + 0.1,
            None,
        )
        .is_some_and(|(_, hit)| hit == Some(id))
}

fn clear_point(physics: &Physics, v: &ParkedVehicle, at: Mat4) -> Option<Vec3> {
    clear_point_indexed(physics, v, at).map(|(_, q)| q)
}

/// Her way out of `v` (standing at `at`) from `her_seat` (else the
/// driver's): the exit point by its entrance, if it lies outside the hull,
/// and whether the way there is blocked: her capsule (0.4 m round, 0.6 to
/// 1.8 m up) swept from her seat to it meets something other than the
/// vehicle (0x8229AC90).
fn exit_way(
    physics: &Physics,
    v: &ParkedVehicle,
    her_seat: Option<u32>,
    at: Mat4,
) -> (Option<Vec3>, bool) {
    let seating = v.spec.seating.as_deref();
    let index = seating.and_then(|s| her_seat.and_then(|n| s.seat(n)).or_else(|| s.driver()));
    let exit = seating.zip(index).and_then(|(s, i)| s.exit_of(i));
    let local = exit
        .and_then(|e| v.spec.entrance_at(e.name))
        .map(|p| Vec3::new(p.x, 0.0, p.z));
    let (lo, hi) = v.spec.bounds;
    let local = local.filter(|p| !(lo.x..=hi.x).contains(&p.x) || !(lo.z..=hi.z).contains(&p.z));
    let place = local.map(|p| at.transform_point3(p));
    let blocked = place.zip(v.id).is_some_and(|(to, id)| {
        let from = at.transform_point3(v.spec.seat.unwrap_or(Vec3::ZERO));
        let (r, low, high) = EXIT_CAPSULE;
        physics.capsule_blocked_past(from, to, r, (low, high), Some(id))
    });
    (place, blocked)
}

/// The launch her ragdoll takes out of a vehicle that died under her, m/s,
/// away from it and [`DEATH_EXIT_ANGLE`] up (0x82428EA0: the speed at
/// 0x82DE889C for the player, 0x82DE8894 for anyone else).
pub const DEATH_EXIT_LAUNCH: f32 = 10.0;
/// How far up from level that launch goes, radians (0x82DE88A0 for the
/// player, 0x82DE8898 for anyone else). From Xenia: the image holds 0.0,
/// but both read 0.7854 (45 degrees) live at the title screen and at the
/// death; something writes them before the title screen (the writer is
/// not found: likely a tunables load).
pub const DEATH_EXIT_ANGLE: f32 = std::f32::consts::FRAC_PI_4;
/// How long she is held down after that exit, seconds (0x822A2178 sets
/// her record's +0x38 from 0x82423848(3.0, …); that it is her time down
/// is inferred).
pub const DEATH_EXIT_DOWN: f32 = 3.0;

/// Out of `v`, which died under her: the 360's death exit (exit 4,
/// 0x822A2178, chosen by 0x822A2B60 for the death message's mode 3,
/// posted by 0x82205BE0). She is put at her seat's own place when her way
/// out is clear, else out at a clear point (0x8229AC90 blocked:
/// 0x822A13D0); no velocity. Her ragdoll is to start with
/// [`death_launch`]. Returns the vehicle's origin, or `None` if it isn't
/// placed.
pub(crate) fn death_exit(
    physics: &Physics,
    v: &ParkedVehicle,
    player: &mut Player,
) -> Option<Vec3> {
    let id = v.id?;
    let at = physics.vehicle_transform(id).filter(|m| m.is_finite())?;
    // Blocked as the 360 finds it (0x822A2178 -> 0x8229AC90): her
    // character's capsule cast where she sits meets something (true:
    // 0x82166660 returns its hits' count, non-zero), her own vehicle's hull
    // counted (its query passes no body to skip), so a seat inside a cab
    // always is; then she goes out by her exit path (0x822A13D0), else
    // stays where she is. The way to her door as before besides.
    let blocked = seat_in_hull(physics, Some(id), at, &v.spec) || exit_way(physics, v, None, at).1;
    let place = if blocked {
        door_out(at, &v.spec)
    } else {
        at.transform_point3(v.spec.seat.unwrap_or(Vec3::ZERO))
    };
    let place = above_ground(physics, place);
    player.step_out_at(physics, place);
    player.character.velocity = Vec3::ZERO;
    player.driving = None;
    player.chase_target = None;
    player.seated = false;
    player.seat_frame = None;
    eprintln!(
        "exit: {} death exit at {place:.2} ({})",
        v.spec.label,
        if blocked {
            "way blocked: put out clear"
        } else {
            "at her seat"
        }
    );
    Some(at.transform_point3(Vec3::ZERO))
}

/// The character capsule the 360's death exit casts where a rider sits
/// (0x8229AC90): radius 0.4 m (0x82B7C0F0), from 0.6 m (0x82B7C0E8) to
/// 1.8 m (0x82B7C0EC) up from her feet.
pub(crate) const EXIT_CAPSULE: (f32, f32, f32) = (0.4, 0.6, 1.8);

/// Whether a rider's capsule at vehicle `id`'s seat ([`EXIT_CAPSULE`],
/// her feet at the seat, the vehicle standing at `at`) meets anything,
/// its own collision shapes included, as the 360's cast meets the cab
/// she sits in. Without a body, its hull box (model space) is asked.
pub(crate) fn seat_in_hull(
    physics: &Physics,
    id: Option<m2_engine::VehicleId>,
    at: Mat4,
    spec: &VehicleSpec,
) -> bool {
    let (r, low, high) = EXIT_CAPSULE;
    let seat = spec.seat.unwrap_or(Vec3::ZERO);
    if id.is_some_and(|id| physics.vehicle_transform(id).is_some()) {
        let feet = at.transform_point3(seat);
        return physics.capsule_blocked_past(feet, feet, r, (low, high), None);
    }
    let (lo, hi) = spec.hull;
    // The capsule's axis, from (low + r) to (high - r) up, sampled.
    (0..=8).any(|k| {
        let y = low + r + (high - low - 2.0 * r) * k as f32 / 8.0;
        let p = seat + Vec3::Y * y;
        p.clamp(lo, hi).distance(p) <= r
    })
}

/// Her ragdoll's launch out of a vehicle that died with its origin at
/// `vehicle`, she at `her`: [`DEATH_EXIT_LAUNCH`] at [`DEATH_EXIT_ANGLE`]
/// up, from it to her across the ground (0x82428EA0); along +Z if she is
/// right over it.
pub fn death_launch(vehicle: Vec3, her: Vec3) -> Vec3 {
    let away = Vec3::new(her.x - vehicle.x, 0.0, her.z - vehicle.z).normalize_or(Vec3::Z);
    away * (DEATH_EXIT_LAUNCH * DEATH_EXIT_ANGLE.cos())
        + Vec3::Y * (DEATH_EXIT_LAUNCH * DEATH_EXIT_ANGLE.sin())
}

/// Whether `v`, standing at `at`, is a boat afloat: its origin (its
/// waterline, [`m2_engine::Physics`]'s boats float on it) under the water
/// there. The 360 asks more of it (a value of the boat's body over 0.01 to
/// dive for it, over 0.9 to be offered it from afar, 0x8229F890 and
/// 0x82440F30, read off its first float point's record +0x50); that this
/// is how far it sits in the water is inferred.
fn afloat(physics: &Physics, v: &ParkedVehicle, at: Mat4) -> bool {
    let o = at.transform_point3(Vec3::ZERO);
    v.spec.is_boat() && physics.water_at(o.x, o.z).is_some_and(|w| o.y < w)
}

/// Whether she gets out of `v` from seat `seat` (`None`, the driver's) by
/// the clips ([`crate::boarding`]): the exit kind is `Animated` and the
/// vehicle has seat data; with the entrance she leaves by (the seat's
/// exit). Not from a boat, whose exits into water swim.
fn animated_exit(physics: &Physics, v: &ParkedVehicle, seat: Option<u32>) -> Option<Option<u32>> {
    let seating = v.spec.seating.as_deref()?;
    if v.spec.is_boat() {
        return None;
    }
    let id = v.id?;
    let at = physics.vehicle_transform(id).filter(|at| at.is_finite())?;
    let (kind, _) = exit_plan(physics, v, seat, at, physics.vehicle_velocity(id));
    if kind != m2_engine::seats::ExitKind::Animated {
        return None;
    }
    let index = seat
        .and_then(|n| seating.seat(n))
        .or_else(|| seating.driver());
    Some(index.and_then(|i| seating.exit_of(i)).map(|e| e.name))
}

/// Whether entrance `entrance` of `v` is blocked for her at `her`
/// ([`m2_engine::seats::entrance_blocked`], 0x8229ADE8): a line from her
/// to it, or from it to the seat it leads to, raised 1 m, meets
/// something other than `v`. Inferred: the seat is the first with a
/// `CanEnter` row for the entrance (the 360 takes the one she would get,
/// 0x8229A1C8, else the one she would take from its rider, 0x8229A3C0),
/// and she is raised as a person whose kind is not 0x614DB965. No
/// entrance data, or no place for either point: not blocked.
fn entrance_blocked(
    physics: &Physics,
    v: &ParkedVehicle,
    entrance: Option<u32>,
    her: Vec3,
) -> bool {
    use m2_engine::seats::{self, LineHit};
    let (Some(e), Some(s)) = (entrance, v.spec.seating.as_deref()) else {
        return false;
    };
    let Some(params) = s.entrance(e).map(|x| x.params) else {
        return false;
    };
    let seat = s
        .seats
        .iter()
        .find(|t| t.rows.iter().any(|r| r.can_enter && r.link_name == e))
        .map(|t| t.name);
    let (Some(door), Some((chair, _))) = (
        entrance_place(physics, v, entrance),
        seat_place(physics, v, seat),
    ) else {
        return false;
    };
    let line = |(from, to): (Vec3, Vec3)| {
        let d = to - from;
        match physics.cast_ray_vehicle(from, d, d.length(), None) {
            None => LineHit::Nothing,
            Some((_, hit)) if hit.is_some() && hit == v.id => LineHit::OwnVehicle,
            Some(_) => LineHit::Other,
        }
    };
    let [a, b] = seats::block_lines(her, door, chair, true);
    seats::entrance_blocked(&params, [line(a), line(b)])
}

/// Where seat `seat` (`SeatLink` name) of `v` is, world space, and the
/// way the vehicle faces (yaw): its `SeatLink` hardpoint node.
/// How long after standing up aboard she is watched ([`deck_verdict`]).
pub const DECK_WATCH: f32 = 5.0;

/// Whether she stayed on the deck she was stood up on, `t` seconds after
/// (log only): off it the moment she swims; on it at [`DECK_WATCH`]
/// seconds, or when she takes a seat again after a second or more, if she
/// stands on it then (her feet more than half a metre up on the boat:
/// the Piranha's deck is 1.06 m, its waterline about 0); else still
/// watched (`None`). A seat taken within the first second says nothing.
pub fn deck_verdict(
    t: f32,
    swimming: bool,
    grounded: bool,
    feet_up_on_it: Option<f32>,
    seated: bool,
) -> Option<&'static str> {
    if swimming {
        return Some("off its deck: she swims");
    }
    let on_deck = feet_up_on_it.is_some_and(|y| y > 0.5);
    if seated {
        return Some(if t >= 1.0 {
            "still on its deck, seated again"
        } else {
            "seated again at once"
        });
    }
    if t < DECK_WATCH {
        return None;
    }
    Some(if grounded && on_deck {
        "still on its deck"
    } else {
        "off its deck"
    })
}

fn seat_place(physics: &Physics, v: &ParkedVehicle, seat: Option<u32>) -> Option<(Vec3, f32)> {
    let s = v.spec.seating.as_deref()?;
    let hardpoint = s.seats[s.seat(seat?)?].hardpoint?;
    let node = v.spec.node_names.iter().position(|&n| n == hardpoint)?;
    let local = v
        .spec
        .node_place(node, v.turret, &v.aims)?
        .w_axis
        .truncate();
    let at = physics.vehicle_transform(v.id?)?;
    let ahead = at.transform_vector3(Vec3::Z);
    Some((at.transform_point3(local), ahead.x.atan2(ahead.z)))
}

/// What of `trigger` she may do: her weapons away, or seated as a passenger
/// of the scripts' helicopter (`aboard`, [`Game::aboard`]), where none is
/// drawn in her hands, only [`Trigger::weapons_away`]'s; on an emplaced gun
/// she mans, all of it. That a passenger can't fire her own weapon from the
/// seat is inferred from its not being drawn. In a vehicle of the scene, at
/// its wheel or its guns, she is seated too: there the trigger is its
/// weapons' and is let through.
///
/// [`Trigger::weapons_away`]: crate::combat::Trigger::weapons_away
pub(crate) fn trigger_allowed(
    player: &crate::player::Player,
    manning: bool,
    aboard: bool,
    trigger: crate::combat::Trigger,
) -> crate::combat::Trigger {
    let passenger = aboard && player.seated && player.driving.is_none();
    if (player.weapons_away() || passenger) && !manning {
        trigger.weapons_away()
    } else {
        trigger
    }
}

/// Her seat in the scripts' helicopter she rides ([`Game::aboard`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AboardSeat {
    /// The helicopter, as the scripts know it.
    pub copter: u32,
    /// Its template's id.
    pub template: u32,
    /// The seat's `SeatLink` `Name`, hashed.
    pub seat: u32,
}

/// Gets her out of `v` at the end of her exit clips: as [`get_out`],
/// standing at `place` (world space), where the last clip left her.
pub(crate) fn get_out_at(
    physics: &Physics,
    v: &ParkedVehicle,
    seat: Option<u32>,
    player: &mut Player,
    place: Vec3,
    facing: f32,
) {
    get_out(physics, v, seat, player);
    let place = above_ground(physics, place);
    player.step_out_at(physics, place);
    player.facing = facing;
    eprintln!(
        "boarding: out of the {} where her clip ends, at {:.2?}",
        v.spec.label,
        place.to_array()
    );
}

/// Gets her out of `v` as [`exit_plan`] has it, to drop to the ground
/// there; ditching or tossed, she keeps the push off (a toss's own push,
/// 0x822A1B70's passed speed, is not traced: it gets the ditch's).
pub(crate) fn get_out(
    physics: &Physics,
    v: &ParkedVehicle,
    seat: Option<u32>,
    player: &mut Player,
) {
    if let Some((id, at)) =
        v.id.and_then(|id| Some((id, physics.vehicle_transform(id)?)))
            .filter(|(_, at)| at.is_finite())
    {
        use m2_engine::seats::ExitKind;
        let velocity = physics.vehicle_velocity(id);
        let (kind, place) = exit_plan(physics, v, seat, at, velocity);
        // Tossed, she is knocked down ([`crate::combat::Combat`] takes
        // it up: 0x822A1B70 sets her time down from `TossGetupSeconds`).
        player.tossed = kind == ExitKind::Toss;
        if kind == ExitKind::Toss {
            // 0x822A1B70's toss only places her: half a metre along the
            // vehicle's up (FUN_82855F48, its up axis, times 0x82B7C128).
            // The exit message carries the vehicle's velocity before the
            // jolt (0x8218A138), and her ragdoll starts with the launch
            // the controller makes of it (0x82428658).
            let up = at.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
            player.drop_at(place + up * 0.5);
            player.character.velocity = Vec3::ZERO;
            let carried = physics.vehicle_velocity_pre_jolt(id);
            let launch = m2_engine::ragdoll_launch::exit_launch(carried);
            player.launch = Some(launch);
            player.last_toss = Some((carried, launch));
        } else if kind == ExitKind::Ditch {
            // Ditching (0x822A1B70): half a metre over the exit's place,
            // pushed off, in the air: she lands as from a jump.
            let out = place - at.transform_point3(Vec3::ZERO);
            player.launch(
                place + Vec3::Y * m2_engine::seats::DITCH_RISE,
                m2_engine::seats::ditch_velocity(velocity, Vec3::new(out.x, 0.0, out.z)),
            );
        } else {
            // By her height over the ground under the door
            // (`Rider_SnapToGroundOrFall` 0x822A23F8, [`over_ground`],
            // [`m2_engine::seats::leave_entrance`]): 3 m or more (out of
            // a hovering helicopter), she falls from there; else onto the
            // ground by the door, not onto a boulder or roof over it; at
            // once (the ground is in). Inferred: the ground is the
            // world's fixed bodies, not the vehicle she leaves.
            use m2_engine::seats::{Leave, leave_entrance};
            let over = over_ground(physics, place);
            if leave_entrance(over) == Leave::Fall {
                player.launch(place, Vec3::ZERO);
                eprintln!("exit: {:.1} m up, she falls", over.unwrap_or(f32::INFINITY));
            } else {
                player.step_out_at(physics, place);
            }
        }
        let f = at.transform_vector3(Vec3::Z);
        player.facing = f.x.atan2(f.z);
        let local = at.inverse().transform_point3(place);
        eprintln!(
            "exit: {} {kind:?} at {:.1} m/s, out at local {:.2?}",
            v.spec.label,
            velocity.length(),
            local.to_array()
        );
    }
    player.out_of_the_vehicle();
    player.driving = None;
    player.chase_target = None;
}

/// Her camera's heading while she is played, on foot or driving (its yaw
/// turns with the mouse; the free camera's stays where it was left), else
/// the free camera's.
fn view_heading(player: Option<&Player>, fly: &FlyCamera) -> f32 {
    player.map_or(fly.yaw, |p| p.yaw)
}

/// The effect template (name hash) pickup template `template` sets off
/// where it lay as it is taken: its `Pickup` record's `PickupEffect`
/// (`Cash (Case)`: `global_particle_explosion_pickup_money`).
///
/// From the 360 code: taking a pickup, walked over (8228F5E8) or its
/// ammunition taken with the use key (8228FE58), runs 0x822905B8, which
/// finds the template the record's `PickupEffect` (word 0x18) names
/// (0x82408B88) and spawns it at the pickup, upright (0x821DD438, through
/// the game's spawner 0x82409B38), before deleting the pickup (0x8228F540).
/// A weapon taken up in place of hers (the swap, 8228FE58) is deleted with
/// no effect. Read here as the first record naming an effect
/// ([`m2_engine::pickup::PickupInfo::effect`]), the 360's choice when no
/// record is passed it; with the use key it is passed the record the
/// ammunition matched, whose own effect, if set, comes first (not
/// followed here: inferred the same).
fn taken_effect(templates: &m2_engine::Templates, template: u32) -> Option<u32> {
    templates.leavings.pickups.get(&template)?.effect
}

/// Whether she takes what `take` says she would, on foot: not dead or
/// down (invented), nor manning a gun. A vehicle's pickup asks with her in
/// the seat, where no gun is manned.
fn may_take(combat: &Combat, take: bool) -> bool {
    combat.down <= 0.0 && combat.manned.is_none() && take
}

/// The rank of a gun the use key takes ([`pickup_rank`]).
const GUN_OFFERED: u8 = 1;

/// How far down the pickups she stands at `p` comes
/// ([`crate::flights::Flights::within_by`]): 0 for what she takes walking
/// over it, [`GUN_OFFERED`] for a gun the use key takes, 2 for what she would
/// leave lying.
///
/// From the 360 code (0x82432F68): each frame the first pickup in reach that
/// walking over takes (0x8228F5E8) is taken, and only a frame without one
/// offers a gun (0x8228F450). So the health a dead soldier leaves is hers
/// though his rifle came down before it.
fn pickup_rank(
    templates: &m2_engine::Templates,
    combat: &Combat,
    p: &crate::flights::Pickup,
) -> u8 {
    use crate::mission::Offer;
    let refill = crate::mission::refill(templates, combat, &p.what);
    let usable = usable_pickup(templates, &p.what, refill);
    match crate::mission::offer(templates, combat, &p.what) {
        Offer::Walk if usable => 0,
        Offer::Equip => GUN_OFFERED,
        Offer::TakeAmmo if usable => GUN_OFFERED,
        _ => 2,
    }
}

/// The gun lying in her reach, she at `at`, that the use key takes: the
/// first of them (0x8228F450). What she walks over is none of the key's.
fn offered_gun<'a>(
    templates: &m2_engine::Templates,
    combat: &Combat,
    flights: &'a crate::flights::Flights,
    at: Vec3,
) -> Option<&'a crate::flights::Pickup> {
    let offered = |p: &crate::flights::Pickup| pickup_rank(templates, combat, p) == GUN_OFFERED;
    flights
        .within_by(at, None, |p| u8::from(!offered(p)))
        .filter(|p| offered(p))
}

/// Whether what lies there (`what`, giving `refill`) is hers to take.
/// From the 360 code (0x8228F5E8, the pickup's records by `Type`): one
/// with no ammunition record (`Type` 1) is always taken (health, as much
/// as there is room for; a munitions laptop, `Type` 0, whose script is
/// then told); money always; one with ammunition records whenever a
/// weapon of hers takes one of them, full or not (each record to the
/// first of her weapons that takes it, 0x82285C98, topping it up as far as
/// it goes).
fn usable_pickup(
    templates: &m2_engine::Templates,
    what: &crate::flights::Leaves,
    refill: crate::combat::Refill,
) -> bool {
    let no_ammo = templates
        .leavings
        .pickups
        .get(&what.template)
        .is_some_and(|t| t.walked.is_empty() && t.kind != m2_engine::pickup::EQUIPMENT);
    let health_only = no_ammo && what.weapon.is_none();
    // A pickup with ammunition records is taken only so, its health
    // records or not (0x8228F5E8 counts a `Type` 1 match alone).
    what.is_money() || health_only || refill.any()
}

/// What a press of the weapon switch picks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Switched {
    /// Of the vehicle she drives: 0 its main gun, 1 the machine gun.
    VehicleGun(usize),
    /// In her hands.
    Hands(Weapon),
}

/// The weapon switch (Tab, the wheel, the pad's right bumper), `pressed`
/// this tick: at the wheel it picks the vehicle's other gun, the main gun
/// or the machine gun (the game's pad layout for a tank has no button of
/// its own for the machine gun, only `Switch_Primary`, from the pause
/// screen's `tControlMap.tank`, vz.wad); on foot the other of the rifle
/// and what she carries in the launcher's place (invented: the layout's
/// `Switch_Primary` steps through her guns). Playtest 8: the vehicle's
/// switch had been left in the free camera's branch, so at the wheel the
/// press went to her hands and the machine gun could not be chosen.
fn switch_weapon(
    pressed: bool,
    driving: bool,
    weapon: Weapon,
    vehicle_gun: usize,
) -> Option<Switched> {
    if !pressed {
        return None;
    }
    Some(if driving {
        Switched::VehicleGun((vehicle_gun + 1) % 2)
    } else {
        Switched::Hands(match weapon {
            Weapon::Rifle => Weapon::Rpg,
            _ => Weapon::Rifle,
        })
    })
}

/// The turret her seat aims this frame is `aimed`; the one it aimed last
/// frame (`last`), if another, is let go. Each let-go turret turns back
/// to centre at its own rules until it rests ([`m2_engine::vehicle::
/// Aimer::centre`]; from the 360 code, `Turret_Step` 0x82275608, flag
/// 0x20). A wreck's turrets stay where they are.
fn release_turrets(
    vehicles: &mut [crate::scene::ParkedVehicle],
    motion: &mut std::collections::HashMap<usize, crate::scene::TurretMotion>,
    last: &mut Option<(usize, usize)>,
    aimed: Option<(usize, usize)>,
    dt: f32,
) {
    if *last != aimed
        && let Some((i, k)) = last.take()
        && let Some(v) = vehicles.get(i)
        && k < v.spec.aimers.len()
    {
        let m = motion.entry(i).or_default();
        m.centring.resize(v.spec.aimers.len(), false);
        m.centring[k] = true;
    }
    if let Some((i, k)) = aimed
        && let Some(c) = motion.get_mut(&i).and_then(|m| m.centring.get_mut(k))
    {
        *c = false;
    }
    *last = aimed;
    for (i, v) in vehicles.iter_mut().enumerate().filter(|(_, v)| !v.wrecked) {
        let Some(m) = motion.get_mut(&i) else {
            continue;
        };
        for k in 0..m.centring.len().min(v.spec.aimers.len()) {
            if !m.centring[k] {
                continue;
            }
            v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
            m.aim_rates.resize(v.spec.aimers.len(), 0.0);
            if v.spec.aimers[k].centre(&mut v.aims[k], &mut m.aim_rates[k], dt) {
                m.centring[k] = false;
            }
        }
    }
}

/// What her gun's scope does this frame ([`Game::aim_lens`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScopeNext {
    Keep,
    Up(m2_engine::binocular_camera::ZoomParams),
    Down,
}

/// Her scope's next state, from the 360 code: a press of the right stick
/// (pad action 22, the on-foot input 0x824333E0) raises the scope with
/// the primary gun's scope record (0x8243AC38, the binocular mode layer
/// 0x820ECBA8 flagged as a sniper's); in that layer the same press lowers
/// it (0x82442D00), and so does her reload starting (`Weapon_StartReload`
/// 0x822857B0 posts message 0xE8B72721, which `Binoculars_Update`
/// 0x824432E0 takes as the end). `scope`: the gun in hand's scope record;
/// `up`: the one up now. `free`: on foot, standing, landed and not in a
/// support call or the PDA, as for the binoculars (inferred: the 360's
/// gate reads other flags, 0x824333E0's +0x4E9, +0x18C and store
/// 0x83656558's +4, not mapped to the port's). A gun changed lowers it.
pub fn scope_next(
    scope: Option<m2_engine::binocular_camera::ZoomParams>,
    up: Option<m2_engine::binocular_camera::ZoomParams>,
    press: bool,
    free: bool,
    reloading: bool,
) -> ScopeNext {
    match (scope, up) {
        (Some(s), Some(u)) if s == u && !press && free && !reloading => ScopeNext::Keep,
        (Some(s), None) if press && free && !reloading => ScopeNext::Up(s),
        (_, None) => ScopeNext::Keep,
        _ => ScopeNext::Down,
    }
}

#[cfg(test)]
mod tests {
    /// A wall across z at 0, facing -z: 4 m wide and 4 m high, its left
    /// half of `surfaces.0` and its right of `surfaces.1`, stood as the
    /// island's object 0 (template 0x51) and as prop 9, with decal tables
    /// that mark concrete and brick (kind 5: 51 and 52, kind 6: 61 and 62)
    /// and leave cloth unmarked. A round does a `PropFragile` harm.
    fn marked_wall(surfaces: (&str, &str)) -> (m2_engine::World, crate::props::Props) {
        use m2_engine::decals::{DecalKeys, DecalRecord, DecalTable};
        use m2_math::glam::Quat;
        let hash = m2_assets::name_hash;
        let mut index = m2_engine::WorldIndex::default();
        index.objects.push(m2_engine::world::ObjectPlacement {
            entity: 0x900,
            model: 1,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0x51,
        });
        let db = &mut index.template_db;
        let keys = |kind: u32| {
            let rows = ["GENERIC", "CONCRETE", "BRICK", "FABRIC"].map(hash);
            let columns = ["Any", "Bullet", "Rocket"].map(hash);
            let (one, two) = (kind * 10 + 1, kind * 10 + 2);
            let cells = vec![0, 0, 0, 0, one, one, 0, two, two, 0, 0, 0];
            DecalKeys::from_cells(kind, rows.to_vec(), columns.to_vec(), cells)
        };
        db.decal_keys = Some(keys(5));
        db.harmless_decal_keys = Some(keys(6));
        db.decal_table = Some(DecalTable {
            records: [51, 52, 61, 62]
                .map(|key| DecalRecord {
                    key,
                    size: [0.08, 0.08, 0.02],
                    textures: [key, 0],
                    tail: [0; 3],
                })
                .to_vec(),
        });
        db.damage = Some(m2_engine::tuning::DamageTable::from_cells(
            ["Any", "Building", "PropFragile"].map(hash).to_vec(),
            ["Any", "Bullet"].map(hash).to_vec(),
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        ));
        db.modifiers.insert(0x51, hash("Building"));
        let p = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let corners = [
            p(-2.0, 0.0),
            p(-2.0, 4.0),
            p(0.0, 4.0),
            p(0.0, 0.0),
            p(2.0, 4.0),
            p(2.0, 0.0),
        ];
        let faces = [[0, 1, 2], [0, 2, 3], [3, 2, 4], [3, 4, 5]];
        let (left, right) = (hash(surfaces.0), hash(surfaces.1));
        let made_of = [left, left, right, right];
        let shape = m2_engine::CollisionShape::mesh_of(&corners, &faces, &made_of).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        for (key, at) in [
            (StaticKey::Object(0), Vec3::ZERO),
            (StaticKey::Entity(9), Vec3::Z * 50.0),
            (StaticKey::Cell(1), Vec3::Z * 90.0),
        ] {
            (world.physics).add_static(key, &shape, at, Quat::IDENTITY);
        }
        let mut props = crate::props::Props::default();
        let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
        props.show_parts_for_test(9, Vec3::Z * 50.0, 0x51, parts, Default::default());
        (world, props)
    }

    /// A `kind` round into `key` of [`marked_wall`] at `x`.
    fn into_wall(key: StaticKey, kind: &str, x: f32) -> crate::combat::Strike {
        let z = match key {
            StaticKey::Entity(_) => 50.0,
            StaticKey::Cell(_) => 90.0,
            _ => 0.0,
        };
        crate::combat::Strike {
            at: Vec3::new(x, 1.5, z),
            damage: 0.0,
            key: Some(key),
            round: 10.0,
            kind: m2_assets::name_hash(kind),
            hers: true,
            flew: Some(Vec3::Z),
        }
    }

    /// The textures of the (small, large) marks that one frame's
    /// `strikes` leave.
    fn marks_of(
        world: &m2_engine::World,
        props: &crate::props::Props,
        strikes: Vec<crate::combat::Strike>,
    ) -> (Vec<u32>, Vec<u32>) {
        let mut combat = crate::combat::Combat::default();
        combat.struck = strikes;
        super::make_decals(world, props, &mut combat);
        let of = |d: &[m2_engine::decals::Decal]| d.iter().map(|d| d.texture).collect();
        (of(&combat.decals.small), of(&combat.decals.large))
    }

    const WALL: StaticKey = StaticKey::Object(0);

    /// Playtest item 27. From the 360 code (0x82296940 into 0x821E59A8): a
    /// rifle round on a wall leaves one mark there, by what it is made of;
    /// where two surfaces meet, one on each; on cloth, which the tables
    /// leave empty, none. A blow isn't a round.
    #[test]
    fn a_round_marks_the_wall_it_strikes_by_its_surface() {
        let (world, props) = marked_wall(("CONCRETE", "BRICK"));
        let small = |strikes| marks_of(&world, &props, strikes).0;
        for key in [WALL, StaticKey::Entity(9)] {
            assert_eq!(small(vec![into_wall(key, "Bullet", -1.0)]), [61]);
            assert_eq!(small(vec![into_wall(key, "Bullet", 1.0)]), [62]);
        }
        let mut both = small(vec![into_wall(WALL, "Bullet", 0.0)]);
        both.sort();
        assert_eq!(both, [61, 62]);
        let mut blow = into_wall(WALL, "Bullet", -1.0);
        blow.flew = None;
        assert!(small(vec![blow]).is_empty());
        let mut combat = crate::combat::Combat::default();
        combat.struck = vec![into_wall(WALL, "Bullet", -1.0)];
        super::make_decals(&world, &props, &mut combat);
        let d = &combat.decals.small[0];
        let middle = Vec3::new(-1.0, 1.5, 0.0);
        assert!(d.vertices.iter().all(|v| v.at.distance(middle) < 0.24));
        let (world, props) = marked_wall(("FABRIC", "FABRIC"));
        let none = marks_of(&world, &props, vec![into_wall(WALL, "Bullet", -1.0)]);
        assert_eq!(none, (vec![], vec![]));
    }

    /// From the 360 code: a rocket's mark goes in the large list.
    #[test]
    fn a_rocket_leaves_a_large_mark() {
        let (world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let got = marks_of(&world, &props, vec![into_wall(WALL, "Rocket", -1.0)]);
        assert_eq!(got, (vec![], vec![61]));
    }

    /// From the 360 code (0x82398A20): kind 5's mark where the round does
    /// what it struck harm, kind 6's where it does none.
    #[test]
    fn a_harmed_wall_is_marked_from_the_other_table() {
        let (mut world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let hit = |world: &_| marks_of(world, &props, vec![into_wall(WALL, "Bullet", 1.0)]).0;
        assert_eq!(hit(&world), [61]);
        let index = std::sync::Arc::get_mut(&mut world.index).unwrap();
        let fragile = m2_assets::name_hash("PropFragile");
        index.template_db.modifiers.insert(0x51, fragile);
        assert_eq!(hit(&world), [51]);
    }

    /// From the 360 code (counter 0x82C2A5C0): two small marks a frame, a
    /// hit that leaves none counting too; the terrain takes none.
    #[test]
    fn a_frame_has_two_small_marks_and_the_terrain_none() {
        let (world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let wall = || into_wall(WALL, "Bullet", 1.0);
        let ground = || into_wall(StaticKey::Cell(1), "Bullet", 1.0);
        let small = |strikes: Vec<_>| marks_of(&world, &props, strikes).0.len();
        assert_eq!(small(vec![wall(), wall(), wall()]), 2);
        assert_eq!(small(vec![ground()]), 0);
        assert_eq!(small(vec![ground(), wall(), wall()]), 1);
    }

    /// From the 360 code: a round that has met the water asks for no mark
    /// (flag 0x20000000 of its +0x9C, 0x82296940), so what it strikes
    /// under the surface has none, nor counts it towards the frame's two.
    #[test]
    fn a_round_into_the_water_marks_nothing_under_it() {
        let (mut world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        world.physics.set_water(2.0);
        let low = || into_wall(WALL, "Bullet", 1.0);
        let dry = || {
            let mut s = low();
            s.at.y = 3.0;
            s
        };
        let small = |strikes: Vec<_>| marks_of(&world, &props, strikes).0.len();
        assert_eq!(small(vec![low()]), 0);
        assert_eq!(small(vec![low(), low(), dry()]), 1);
    }

    /// A table that did not load shows: no mark, rather than a generic one
    /// that looks like it worked.
    #[test]
    fn without_its_table_a_round_leaves_no_mark() {
        let (mut world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let index = std::sync::Arc::get_mut(&mut world.index).unwrap();
        index.template_db.harmless_decal_keys = None;
        let got = marks_of(&world, &props, vec![into_wall(WALL, "Bullet", 1.0)]);
        assert_eq!(got, (vec![], vec![]));
    }

    /// From the 360 code: an object with `DisableDecals` takes none, one
    /// whose `DisableDamageEffect` names the round's key none of that
    /// round's; neither counts towards the frame's two.
    #[test]
    fn an_object_that_takes_no_decals_has_no_marks() {
        let (mut world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let index = std::sync::Arc::get_mut(&mut world.index).unwrap();
        let rocket = m2_assets::name_hash("Rocket");
        index.template_db.undecaled.insert((0x51, rocket));
        let hit = |world: &_, kind| marks_of(world, &props, vec![into_wall(WALL, kind, 1.0)]);
        assert_eq!(hit(&world, "Rocket"), (vec![], vec![]));
        assert_eq!(hit(&world, "Bullet"), (vec![61], vec![]));
        let index = std::sync::Arc::get_mut(&mut world.index).unwrap();
        index.template_db.no_decals.insert(0x51);
        assert_eq!(hit(&world, "Bullet"), (vec![], vec![]));
    }

    /// A mark goes as its wall does (360: 0x821C3FB0), and stays as the
    /// wall is put up again as a prop to break a part at a time.
    #[test]
    fn a_mark_goes_with_its_wall() {
        let (mut world, props) = marked_wall(("CONCRETE", "CONCRETE"));
        let mut combat = crate::combat::Combat::default();
        combat.struck = vec![into_wall(WALL, "Bullet", 1.0)];
        super::make_decals(&world, &props, &mut combat);
        combat.struck.clear();
        let mut left = |world: &_| {
            super::make_decals(world, &props, &mut combat);
            combat.decals.small.len()
        };
        assert_eq!(left(&world), 1);
        let prop = StaticKey::Entity(crate::destruct::key(0));
        world.physics.remove_static(WALL);
        let corners = [(-2.0, 0.0), (0.0, 4.0), (2.0, 0.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
        let left_of_it = m2_engine::CollisionShape::mesh(&corners, &[[0, 1, 2]]).unwrap();
        let turn = m2_math::glam::Quat::IDENTITY;
        world
            .physics
            .add_static(prop, &left_of_it, Vec3::ZERO, turn);
        assert_eq!(left(&world), 1);
        world.physics.remove_static(prop);
        assert_eq!(left(&world), 0);
    }

    /// Behind a jeep like the Raven: with a gunner of a faction at peace
    /// with her in the bed, whose seat can't be hijacked, that entrance gives
    /// her no seat and nothing is offered; with the bed empty its gun is.
    #[test]
    fn a_manned_guns_entrance_offers_nothing() {
        use m2_engine::seats::{Entrance, EntranceParams, EntranceToSeatRow, Seat, VehicleSeats};
        use m2_math::glam::Vec3;
        let hash = m2_assets::name_hash;
        let seat = |name: &str, entrance: &str, driver: bool| Seat {
            name: hash(name),
            hardpoint: None,
            driver,
            gunner: !driver,
            hijackable: driver,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: 5.0,
            die_action: Default::default(),
            rows: vec![EntranceToSeatRow {
                link_name: hash(entrance),
                can_enter: true,
                can_exit: true,
            }],
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        let entrance = |name: &str| Entrance {
            name: hash(name),
            hardpoint: None,
            params: EntranceParams::default(),
        };
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = "car".into();
        spec.entrances = vec![
            (entrance("entrance_driver"), Vec3::new(2.0, 0.0, 1.0)),
            (entrance("entrance_gunner"), Vec3::new(0.0, 0.0, -3.5)),
        ];
        spec.seating = Some(std::sync::Arc::new(VehicleSeats {
            seats: vec![
                seat("seat_driver", "entrance_driver", true),
                seat("seat_gunner", "entrance_gunner", false),
            ],
            entrances: spec.entrances.iter().map(|e| e.0).collect(),
            ..Default::default()
        }));
        let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        let id = world.physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
        (scene.vehicles).push(crate::traffic::tests::parked(spec, id, 0x90));
        scene.world = Some(world);
        // Behind it, looking its way.
        let mut her = crate::player::Player::new(0.0, 0.0, -4.0, None);
        her.landed = true;
        her.yaw = 0.0;
        her.character.position = Vec3::new(0.0, 0.0, -4.0);
        scene.player = Some(her);
        let camera = crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = super::Game::new(scene, camera);
        game.on_foot = true;
        let mut offered = |crew: &[(&str, &str)]| {
            game.scene.vehicles[0].crew = crew
                .iter()
                .map(|&(s, w)| (s.to_owned(), w.to_owned()))
                .collect();
            let info = game.hud_info(None);
            (info.action.map(|a| a.0), info.can_enter.is_some())
        };
        let use_it = crate::action_prompt::Action::Use.kind();
        assert_eq!(offered(&[]), (Some(use_it), true), "the empty gun");
        assert_eq!(offered(&[("seat_gunner", "OC Soldier")]), (None, false));
    }

    /// AllCon002's shelling, whose owner is China: the soldier a shell
    /// hurts, the one hurt by what it sets off, the vehicle and the prop it
    /// wears down are none of hers and nobody is provoked. A shell of hers,
    /// or with no owner named, is.
    #[test]
    fn a_strike_its_script_gives_another_is_not_held_against_her() {
        use crate::combat::{Explosive, Field, Trigger, tests::test_blast};
        use crate::npc::{Brain, Npc, tests::rig};
        use m2_engine::{ordnance, physics::StaticKey};
        use m2_game::airstrike::{Fuse, Launch};
        use m2_math::glam::{Quat, Vec3};
        const SHELL: u32 = 0x8000_0001;
        const BLAST: u32 = 0x8000_0002;
        const FIRE: u32 = 0x8000_0003;
        const CRATE: u32 = 0x8000_0004;
        const CHINA: u32 = 0x40;
        let ahead = Brain::Post { facing: 0.0 };
        for (owner, hers) in [
            (Some(CHINA), false),
            (Some(m2_game::mission::PLAYER), true),
            (None, true),
        ] {
            let mut index = m2_engine::world::WorldIndex::default();
            let db = &mut index.template_db;
            db.names.insert(SHELL, "Test Shell".into());
            let projectile = ordnance::ProjectileInfo {
                leaves: vec![BLAST],
                ..Default::default()
            };
            db.ordnance.projectiles.insert(SHELL, projectile);
            let blast = ordnance::BlastInfo {
                radius: 8.0,
                damage: 60.0,
                min_damage: 20.0,
                force: 300.0,
                ..Default::default()
            };
            db.ordnance.blasts.insert(BLAST, blast);
            // As the world is worn by it, and what its timer sets off.
            let worn = m2_engine::durability::Explosion {
                radius: 8.0,
                damage: 60.0,
                least: 20.0,
                force: 300.0,
                kind: 0,
            };
            db.explosions.insert(BLAST, worn);
            let timer = ordnance::TimerInfo {
                seconds: 2.0,
                spawns: Some(BLAST),
                ..Default::default()
            };
            db.ordnance.timers.insert(BLAST, timer);
            db.durability.insert(CRATE, crate_of(1000.0));
            // What the bomblet's effect lights.
            db.names.insert(FIRE, crate::combat::fx::BOMBLET.into());
            let ignitor = m2_engine::fire::Ignitor {
                radius: 2.0,
                least: 10.0,
                most: 50.0,
            };
            let fire = m2_engine::fire::FireTemplate {
                ignitor,
                life: None,
            };
            db.fires.insert(FIRE, fire);
            let shell = m2_game::api::Command::Ordnance {
                guid: 0x71,
                what: "Test Shell".into(),
                at: [0.0, 20.0, 0.0],
                launch: Launch::Velocity([0.0, -60.0, 0.0]),
                fuse: Fuse::Impact,
                target: None,
                owner,
            };
            let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
            scene.strikes.start(&shell, db);
            let mut world = m2_engine::World::by_hand(index).unwrap();
            let floor = m2_engine::CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
            let below = Vec3::new(0.0, -1.0, 0.0);
            (world.physics).add_static(StaticKey::Cell(1), &floor, below, Quat::IDENTITY);
            let car = Vec3::new(-5.0, 0.1, 0.0);
            let spec = crate::npc::tests::tank(Default::default());
            let id = world.physics.add_vehicle(&spec, car, 0.0);
            (scene.vehicles).push(crate::traffic::tests::parked(spec, id, 0x90));
            // One comes loose, one is worn.
            let (loose, worn) = (Vec3::new(0.0, 0.5, 5.0), Vec3::new(0.0, 0.5, -5.0));
            (scene.props).show_loose_for_test(&mut world.physics, 2, loose);
            let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
            (scene.props).show_parts_for_test(3, worn, CRATE, parts, Default::default());
            world.physics.step(DT);
            scene.world = Some(world);
            scene.player = Some(crate::player::Player::new(0.0, 0.0, -100.0, None));
            // One by the shell, one by the drum it sets off.
            for x in [3.0, 14.0] {
                let at = Vec3::new(x, 0.0, 0.0);
                let mut n = Npc::new(0, &rig(), at, 0.0, ahead.clone(), Some(1));
                n.faction = Some("Allied");
                n.hp = 1000.0;
                scene.people.npcs.push(n);
            }
            scene.explosives.push(Explosive {
                entity: None,
                object: 0,
                at: Vec3::new(7.0, 0.5, 3.0),
                size: 0.5,
                hp: 1.0,
                gone: false,
                row: None,
                burn: None,
                burning: None,
                blast: Some(m2_engine::weapons::Blast {
                    radius: 9.0,
                    ..test_blast()
                }),
                damaged_at: None,
                damaged: false,
                by_another: false,
            });
            let mut game =
                super::Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
            for _ in 0..60 {
                game.strike_impacts(DT);
            }
            assert_eq!(game.scene.strikes.went_off, 1);
            let asked = std::mem::take(&mut game.combat.game_fx);
            let db = &game.scene.world.as_ref().unwrap().index.template_db;
            game.combat.start_fires(&asked, db);
            let lit = game.combat.fires_of_others();
            assert_eq!(lit, [!hers], "the fire the shell lights");
            let thrown = StaticKey::Entity(2);
            assert!(game.scene.props.knocked_loose(2).is_some(), "thrown");
            assert_eq!(game.combat.thrown_by_others(thrown), !hers);
            let worn = StaticKey::Entity(3);
            let health = |g: &super::Game| {
                let world = g.scene.world.as_ref().unwrap();
                g.destruction.health_of(world, &g.scene.props, worn)
            };
            assert!(health(&game).is_some_and(|(most, left)| left < most));
            assert_eq!(game.destruction.struck_by_others(3), !hers);
            // The drum's blast, and what the shell's timer sets off.
            assert_eq!(game.combat.fuses_hers(), [hers; 2]);
            let by_shell: Vec<_> = game
                .scene
                .people
                .npcs
                .iter()
                .map(|n| n.hp < 1000.0)
                .collect();
            assert_eq!(by_shell, [true, false], "who the shell reaches");
            assert!(game.scene.vehicles[0].damage > 0.0);
            let scene = &mut game.scene;
            let mut field = Field {
                physics: &mut scene.world.as_mut().unwrap().physics,
                player: scene.player.as_mut().unwrap(),
                people: &mut scene.people,
                vehicles: &mut scene.vehicles,
                arsenal: &scene.arsenal,
                explosives: &mut scene.explosives,
            };
            game.combat.step(&mut field, Trigger::default(), DT);
            assert!(scene.explosives[0].gone);
            let people = &mut scene.people;
            assert!(people.npcs[1].hp < 1000.0, "the drum reaches the second");
            let blamed: Vec<_> = people.npcs.iter().map(|n| n.hurt_by_her).collect();
            assert_eq!(blamed, [hers; 2], "owner {owner:?}");
            assert_eq!(game.combat.hurt_by_her.contains(&id), hers);
            assert_eq!(game.combat.others_went_off.len(), if hers { 0 } else { 2 });
            people.pursue(DT);
            assert_eq!(people.pursuit.contains_key("Allied"), hers, "{owner:?}");
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// The durability of a prop of `health`, that doesn't burn or collapse.
    fn crate_of(health: f32) -> m2_engine::durability::Durability {
        m2_engine::durability::Durability {
            health,
            invincible: false,
            collapse: None,
            burn: None,
        }
    }

    /// Makes `"test_fire"` a fire.
    fn with_fire(db: &mut m2_engine::Templates) {
        let ignitor = m2_engine::fire::Ignitor {
            radius: 2.0,
            least: 10.0,
            most: 50.0,
        };
        let fire = m2_engine::fire::FireTemplate {
            ignitor,
            life: None,
        };
        db.names.insert(0xf1e, "test_fire".into());
        db.fires.insert(0xf1e, fire);
    }

    fn lights(state: u32) -> m2_engine::StateFx {
        m2_engine::StateFx {
            part: 0,
            state,
            effect: m2_assets::name_hash("test_fire"),
            at: Some(m2_math::glam::Vec3::ZERO),
        }
    }

    /// A blast of the fight's that is another's strike's: what it throws,
    /// what it wears, the barrel it blows up and the fire that lights are
    /// none of hers. Of one of hers, all are.
    #[test]
    fn a_blast_hands_whose_strike_it_is_to_what_it_hits() {
        use m2_engine::physics::StaticKey;
        use m2_math::glam::Vec3;
        const BARREL: u32 = 0xba;
        const CRATE: u32 = 0xbb;
        for others in [true, false] {
            let mut index = m2_engine::world::WorldIndex::default();
            let db = &mut index.template_db;
            with_fire(db);
            db.durability.insert(BARREL, crate_of(1.0));
            db.durability.insert(CRATE, crate_of(1e4));
            db.leavings.spawns.insert(BARREL, vec![10]);
            let explosion = m2_engine::durability::Explosion {
                radius: 6.0,
                damage: 300.0,
                least: 0.0,
                force: 500.0,
                kind: 0,
            };
            db.explosions.insert(10, explosion);
            let mut world = m2_engine::World::by_hand(index).unwrap();
            let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
            for (e, template, x) in [(1, BARREL, 1.0), (3, CRATE, -1.0)] {
                let parts = m2_engine::ModelParts::by_hand(&[], &[], Vec::new());
                let at = Vec3::X * x;
                (scene.props).show_parts_for_test(e, at, template, parts, Default::default());
            }
            let collapse = vec![lights(m2_engine::StateFx::COLLAPSE)];
            scene.props.state_fx_for_test(1, collapse);
            (scene.props).show_loose_for_test(&mut world.physics, 2, Vec3::Z);
            scene.world = Some(world);
            let camera = crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = super::Game::new(scene, camera);
            if others {
                game.combat.others_went_off.push(Vec3::ZERO);
            }
            game.hit_world_with(Vec::new(), vec![Vec3::ZERO]);
            assert_eq!(game.destruction.struck_by_others(3), others, "worn");
            assert!(game.scene.props.knocked_loose(2).is_some());
            assert_eq!(game.combat.thrown_by_others(StaticKey::Entity(2)), others);
            assert!(game.destruction.blew_up.contains(&1));
            assert_eq!(game.combat.fuses_hers(), [!others], "its blast");
            let asked = std::mem::take(&mut game.combat.game_fx);
            let db = &game.scene.world.as_ref().unwrap().index.template_db;
            game.combat.start_fires(&asked, db);
            assert_eq!(game.combat.fires_of_others(), [others], "its fire");
        }
    }

    /// A prop another's strike threw into a soldier hurts him on nobody's
    /// account; one hers did, on hers.
    #[test]
    fn a_thrown_prop_hurts_on_the_account_of_whose_strike_threw_it() {
        use m2_engine::physics::{PersonBump, StaticKey};
        use m2_math::glam::Vec3;
        for others in [true, false] {
            let index = m2_engine::world::WorldIndex::default();
            let mut world = m2_engine::World::by_hand(index).unwrap();
            let mut props = super::Props::default();
            props.show_body_for_test(&mut world.physics, 2, Vec3::X);
            let debris = props.bodies_near(&world.physics, Vec3::X, 5.0)[0].2[0];
            let mut people = crate::npc::People::default();
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let rig = crate::npc::tests::rig();
            let mut n = crate::npc::Npc::new(0, &rig, Vec3::ZERO, 0.0, post, Some(1));
            n.hp = 1e6;
            let person = n.character.position;
            people.npcs.push(n);
            let mut combat = super::Combat::default();
            combat.threw(vec![StaticKey::Entity(2)], others);
            let bump = PersonBump {
                debris,
                event: m2_engine::run_over::Event {
                    size: 1e5,
                    closing: 20.0,
                },
                at: Vec3::X,
                person,
                velocity: Vec3::ZERO,
                mass: 80.0,
                body_speed: 20.0,
            };
            let mut destruction = super::Destruction::default();
            super::person_bumps(
                &mut world,
                &mut props,
                &mut people,
                None,
                &mut destruction,
                None,
                &mut combat,
                vec![bump],
            );
            assert!(people.npcs[0].hp < 1e6, "hurt");
            assert_eq!(people.npcs[0].hurt_by_her, !others);
        }
    }

    /// The fires the island's explosives (the fuel tanks) light as their
    /// states change are the strike's that hurt them.
    #[test]
    fn a_fuel_tanks_fire_is_whose_strike_hurt_it() {
        use m2_math::glam::Mat4;
        for others in [true, false] {
            let mut db = m2_engine::Templates::default();
            with_fire(&mut db);
            let mut combat = super::Combat::default();
            let state = m2_engine::StateFx::DAMAGE;
            let effects = [lights(state), lights(m2_engine::StateFx::COLLAPSE)];
            let tank = |object, by_another| crate::combat::Explosive {
                entity: None,
                object,
                at: m2_math::glam::Vec3::ZERO,
                size: 1.0,
                hp: 1.0,
                gone: false,
                row: None,
                burn: None,
                burning: None,
                blast: None,
                damaged_at: None,
                damaged: true,
                by_another,
            };
            // The other one's cause is not this one's.
            let tanks = [tank(4, !others), tank(5, others)];
            super::start_state(&effects, state, (5, Mat4::IDENTITY), &tanks, &mut combat);
            let asked = std::mem::take(&mut combat.game_fx);
            combat.start_fires(&asked, &db);
            assert_eq!(combat.fires_of_others(), [others]);
        }
    }

    #[test]
    fn a_dead_hero_takes_nothing() {
        let mut combat = super::Combat::default();
        assert!(super::may_take(&combat, true));
        combat.down = 30.0;
        assert!(!super::may_take(&combat, true));
    }

    // #1551: the moat before the villa stands over the sea's level, and a
    // tank under it is as deep in water as one in the sea.
    #[test]
    fn a_river_above_the_sea_counts_as_water_for_a_vehicle() {
        use m2_engine::durability::SINK_SHARE;
        use m2_math::glam::{Mat4, Vec3};
        let mut p = m2_engine::Physics::new();
        let tank = (Vec3::new(-1.8, 0.0, -3.5), Vec3::new(1.8, 2.5, 3.5));
        let at = |x: f32, y: f32| Mat4::from_translation(Vec3::new(x, y, 0.0));
        assert_eq!(super::box_under_water(&p, tank, at(0.0, 0.0)), 0.0);
        p.set_water(-36.0);
        // 4 m of water over the middle 64 m, none past it.
        p.set_inland(std::sync::Arc::new(m2_assets::water::WaterHeights {
            columns: 2,
            rows: 2,
            cell: 64.0,
            origin: [-32.0, -32.0],
            heights: vec![4.0; 4],
            wet: Vec::new(),
        }));
        assert_eq!(super::box_under_water(&p, tank, at(0.0, 0.0)), 1.0);
        assert!(super::box_under_water(&p, tank, at(0.0, 3.8)) < SINK_SHARE);
        assert_eq!(super::box_under_water(&p, tank, at(100.0, 0.0)), 0.0);
        assert_eq!(super::box_under_water(&p, tank, at(100.0, -40.0)), 1.0);
    }

    #[test]
    fn the_deck_watch_says_whether_she_stayed_on_the_deck() {
        use super::{DECK_WATCH, deck_verdict};
        // Standing on the Piranha's deck (1.06 m): watched, then on it.
        assert_eq!(deck_verdict(1.0, false, true, Some(1.06), false), None);
        assert_eq!(
            deck_verdict(DECK_WATCH, false, true, Some(1.06), false),
            Some("still on its deck")
        );
        // In the water: off it at once.
        assert_eq!(
            deck_verdict(0.5, true, false, Some(-0.4), false),
            Some("off its deck: she swims")
        );
        // Fallen to the waterline or still falling at the end: off it.
        assert_eq!(
            deck_verdict(DECK_WATCH, false, true, Some(0.1), false),
            Some("off its deck")
        );
        assert_eq!(
            deck_verdict(DECK_WATCH, false, false, Some(1.06), false),
            Some("off its deck")
        );
        // Walked to the wheel and sat: on it.
        assert_eq!(
            deck_verdict(2.0, false, true, Some(0.9), true),
            Some("still on its deck, seated again")
        );
        assert_eq!(
            deck_verdict(0.2, false, true, Some(0.9), true),
            Some("seated again at once")
        );
    }

    /// A scripted move, however far, raises no loading screen by itself
    /// (0x8232F1D8); it counts as a placement.
    #[test]
    fn a_far_move_is_only_a_move() {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let before = game.placements;
        game.teleported();
        assert_eq!(game.arrival, None);
        assert_eq!(game.placements, before + 1);
    }

    /// Her on foot in an empty world, with a smoke item to call in.
    fn game_with_a_smoke_item() -> Game {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
        p.landed = true;
        game.scene.player = Some(p);
        game.on_foot = true;
        game.support.set_stock(vec![crate::support::Stocked {
            key: "crates".into(),
            name: "Crates".into(),
            method: "Smoke".into(),
            count: 1,
            ..Default::default()
        }]);
        game
    }

    /// Everything she could ask at once.
    fn asks_all() -> Intent {
        Intent {
            movement: m2_math::glam::Vec2::X,
            look: m2_math::glam::Vec2::new(0.1, 0.2),
            jump: false,
            trigger: crate::combat::Trigger {
                fire: true,
                aim: true,
                throw: true,
                throw_held: true,
                select: Some(crate::combat::Weapon::Rifle),
                ..Default::default()
            },
            ..Intent::default()
        }
    }

    /// The open support menu claims pad bits 1 to 12 and 20 (0x82374E98):
    /// the look, the aim, the throw and the weapon switch are still hers,
    /// and the switch that shuts it is not lost.
    #[test]
    fn an_open_support_menu_leaves_her_what_the_360s_does() {
        let mut game = game_with_a_smoke_item();
        // Her stick and fire already down as it opens: no fresh press of
        // the menu's, so it stays open.
        let mut asked = asks_all();
        asked.trigger.select = None;
        let mut open = asked;
        open.trigger.support = true;
        game.call_support(open, 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Menu);
        let left = game.call_support(asked, 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Menu);
        assert_eq!(left.look, asked.look);
        assert!(left.trigger.aim && left.trigger.throw && left.trigger.throw_held);
        // The left stick and the right trigger are the menu's.
        assert_eq!(left.walking(), m2_math::glam::Vec2::ZERO);
        assert!(!left.trigger.fire);
        let left = game.call_support(asks_all(), 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Idle);
        assert_eq!(left.trigger.select, Some(crate::combat::Weapon::Rifle));
        assert!(!left.trigger.fire);
        // Shut, all of it is hers again.
        let left = game.call_support(asks_all(), 0.1);
        assert_eq!(left.walking(), m2_math::glam::Vec2::X);
        assert!(left.trigger.fire);
    }

    /// A scene that starts with the menu open leaves the menu its keys and
    /// her none: the cinematic layer (0x12) lies under the menu's (0x15)
    /// and over hers (0x0E), and claims every button.
    #[test]
    fn a_scene_under_an_open_support_menu_leaves_her_nothing() {
        let mut game = game_with_a_smoke_item();
        let mut asked = asks_all();
        asked.trigger.select = None;
        let mut open = asked;
        open.trigger.support = true;
        game.call_support(open, 0.1);
        game.cinematic = true;
        let left = game.call_support(asked, 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Menu);
        assert_eq!(left, Intent::default());
        // Nor by the press that shuts it.
        let left = game.call_support(asks_all(), 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Idle);
        assert_eq!(left, Intent::default());
    }

    /// The support menu open, nothing held down.
    fn game_with_the_menu_open() -> Game {
        let mut game = game_with_a_smoke_item();
        let mut open = Intent::default();
        open.trigger.support = true;
        game.call_support(open, 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Menu);
        game
    }

    /// The menu's script shuts it on any button of its own that is no use
    /// there (the left stick, X and B among them), so she walks out of an
    /// open menu: it never holds her standing (#1739).
    #[test]
    fn she_walks_out_of_an_open_support_menu() {
        use m2_math::glam::Vec2;
        for way in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
            let mut game = game_with_the_menu_open();
            let walk = Intent {
                movement: way,
                ..Intent::default()
            };
            // The push that shuts it is the menu's; held on, she walks.
            assert_eq!(game.call_support(walk, 0.1).walking(), Vec2::ZERO);
            assert_eq!(game.support.phase, crate::support::Phase::Idle, "{way}");
            assert_eq!(game.call_support(walk, 0.1).walking(), way);
            assert_eq!(game.support.call_in, None);
        }
        let mut reload = Intent::default();
        reload.trigger.reload = true;
        let mut melee = Intent::default();
        melee.trigger.melee = true;
        for press in [reload, melee] {
            let mut game = game_with_the_menu_open();
            assert_eq!(game.call_support(press, 0.1), Intent::default());
            assert_eq!(game.support.phase, crate::support::Phase::Idle);
            assert_eq!(game.support.call_in, None);
        }
    }

    /// A stick is a press from half way over (0x8225D188), once: one under
    /// that, or over since before the menu opened, leaves it open.
    #[test]
    fn only_a_fresh_push_past_half_way_shuts_the_menu() {
        use m2_math::glam::Vec2;
        let push = |by: f32| Intent {
            movement: Vec2::new(0.0, by),
            ..Intent::default()
        };
        let mut game = game_with_a_smoke_item();
        let mut open = push(1.0);
        open.trigger.support = true;
        game.call_support(open, 0.1);
        for by in [1.0, 1.0, 0.0, 0.4, 0.0] {
            game.call_support(push(by), 0.1);
            assert_eq!(game.support.phase, crate::support::Phase::Menu, "{by}");
        }
        game.call_support(push(0.6), 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Idle);
    }

    /// Fire in the open menu uses the item chosen, as the confirm button
    /// does; fire held since before it opened does not.
    #[test]
    fn fire_uses_the_support_menus_item() {
        let mut fire = Intent::default();
        fire.trigger.fire = true;
        let mut game = game_with_a_smoke_item();
        let mut open = fire;
        open.trigger.support = true;
        game.call_support(open, 0.1);
        game.call_support(fire, 0.1);
        assert_eq!(game.support.phase, crate::support::Phase::Menu);
        game.call_support(Intent::default(), 0.1);
        let left = game.call_support(fire, 0.1);
        assert!(!left.trigger.fire, "the press was the menu's");
        assert_eq!(game.support.phase, crate::support::Phase::Idle);
        assert_eq!(game.support.call_in.take().as_deref(), Some("crates"));
        // Held on, it is her gun's from the next tick, as on the 360: the
        // on-foot handler fires on the held button (0x824352F8). It uses
        // no second item.
        for _ in 0..5 {
            let left = game.call_support(fire, 0.1);
            assert!(left.trigger.fire);
            assert_eq!(game.support.phase, crate::support::Phase::Idle);
            assert_eq!(game.support.call_in, None);
        }
    }

    /// What was down while a dialog box, the scripts or the streaming had
    /// the controls is no fresh press once they are back: the menu under it
    /// stays open and uses nothing until the stick or the trigger is let go
    /// and pushed again. With a box up the pad's readings never reach the
    /// step (`main.rs` feeds them to an input of the box's own), so what
    /// was held shows only as it ends.
    #[test]
    fn what_was_held_through_a_dialog_is_no_press_of_the_menus() {
        let tick = 1.0 / 60.0;
        let walk = Intent {
            movement: m2_math::glam::Vec2::Y,
            ..Intent::default()
        };
        let mut fire = Intent::default();
        fire.trigger.fire = true;
        type Take = fn(&mut Game, bool);
        let dialog: Take = |g, on| g.dialog_up = on;
        let locked: Take = |g, on| g.input_locked = on;
        let stopped: Take = |g, on| g.stopped = on;
        for (held, used) in [(walk, None), (fire, Some("crates"))] {
            for (what, take, seen) in [
                ("dialog", dialog, Intent::default()),
                ("locked", locked, held),
                ("stopped", stopped, held),
            ] {
                let mut game = game_with_a_smoke_item();
                let mut open = Intent::default();
                open.trigger.support = true;
                game.step(open, tick);
                assert_eq!(game.support.phase, crate::support::Phase::Menu);
                take(&mut game, true);
                for _ in 0..3 {
                    game.step(seen, tick);
                }
                take(&mut game, false);
                for _ in 0..3 {
                    game.step(held, tick);
                    let phase = game.support.phase;
                    assert_eq!(phase, crate::support::Phase::Menu, "{what} {used:?}");
                    assert_eq!(game.support.call_in, None);
                }
                game.step(Intent::default(), tick);
                assert_eq!(game.support.phase, crate::support::Phase::Menu);
                game.step(held, tick);
                assert_eq!(game.support.phase, crate::support::Phase::Idle);
                assert_eq!(game.support.call_in.as_deref(), used);
            }
        }
    }

    /// The laser designator is a gun (0x823911F0): she walks about with it
    /// in her hands, and only fire is the laser's.
    #[test]
    fn she_walks_with_the_laser_designator_in_her_hands() {
        let mut game = game_with_a_smoke_item();
        assert!(game.support.equip("Laser Designator"));
        let mut asked = asks_all();
        asked.trigger.select = None;
        asked.sprint = true;
        asked.jump = true;
        for _ in 0..3 {
            let left = game.call_support(asked, 0.1);
            assert!(game.support.lasing());
            assert_eq!(left.walking(), asked.walking());
            assert!(left.sprint && left.jump && left.trigger.aim);
            assert_eq!(left.look, asked.look);
            assert!(!left.trigger.fire && !left.trigger.throw);
        }
    }

    /// An item picked in the menu, whether the scripts then take the call
    /// or refuse it, keeps none of her controls.
    #[test]
    fn a_call_made_or_refused_gives_her_controls_back_at_once() {
        let mut game = game_with_a_smoke_item();
        let mut open = Intent::default();
        open.trigger.support = true;
        game.call_support(open, 0.1);
        let pick = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        game.call_support(pick, 0.1);
        assert_eq!(game.support.call_in.take().as_deref(), Some("crates"));
        let left = game.call_support(asks_all(), 0.1);
        assert_eq!(left.walking(), m2_math::glam::Vec2::X);
        assert!(left.trigger.fire && left.trigger.throw);
        assert_eq!(left.trigger.select, Some(crate::combat::Weapon::Rifle));
    }

    /// A load takes the scripts that handed her a smoke or waited on a
    /// call: neither holds her after it.
    #[test]
    fn a_load_leaves_no_call_or_smoke_behind() {
        let mut game = game_with_a_smoke_item();
        game.support.phase = crate::support::Phase::Menu;
        game.combat.smoke = Some(crate::combat::Smoke::of("Smoke Designator", None));
        game.combat.to_throw = true;
        game.reset_for_load();
        assert_eq!(game.support.phase, crate::support::Phase::Idle);
        assert!(!game.combat.to_throw && game.combat.smoke.is_none());
        assert_eq!(game.combat.explosive_shown().0, "Grenade");
    }

    /// 0x83133EEB: while the scripts wait for the streaming no game time
    /// passes; the loading screen's own time does.
    #[test]
    fn the_loading_screens_time_runs_while_the_world_stands() {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.arrival = Some(0.0);
        game.stopped = true;
        game.step(Intent::default(), 0.5);
        assert_eq!(game.arrival, Some(0.5));
        game.stopped = false;
        game.step(Intent::default(), 0.5);
        assert_eq!(game.arrival, Some(1.0));
    }

    /// #809's 11-27 PmcCon031: the flung R90 lay on the water and sank
    /// under her. A vehicle counting towards its sinking, or sunk, is in
    /// the water; one on land isn't.
    #[test]
    fn a_vehicle_in_the_water_says_so() {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        assert!(!game.vehicle_in_water(3));
        game.in_water.insert(3, 1.0);
        assert!(game.vehicle_in_water(3));
        game.in_water.remove(&3);
        game.sunk.insert(3);
        assert!(game.vehicle_in_water(3));
        assert!(!game.vehicle_in_water(4));
    }

    #[test]
    fn vehicles_are_not_parked_against_a_rock() {
        use m2_engine::{CollisionShape, Physics, StaticKey};
        use m2_math::glam::{Quat, Vec3};
        let mut p = Physics::new();
        let half = 50.0;
        let ground = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let floor = CollisionShape::mesh(&ground, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        p.add_static(StaticKey::Cell(1), &floor, Vec3::ZERO, Quat::IDENTITY);
        let rock = CollisionShape::cuboid(Vec3::splat(1.0));
        p.add_static(
            StaticKey::Object(0),
            &rock,
            Vec3::new(4.0, 1.0, 0.0),
            Quat::IDENTITY,
        );
        p.step(1.0 / 60.0);
        // A semi's hull, 3.8 m wide and 9.5 m long, resting on the ground.
        let bounds = (Vec3::new(-1.9, 0.0, -4.6), Vec3::new(1.9, 4.4, 4.9));
        // The ground under its wheels alone doesn't block it.
        assert!(super::hull_clear(
            &p,
            bounds,
            Vec3::new(-10.0, 0.0, 0.0),
            Quat::IDENTITY
        ));
        // With its side against the rock it may not park there...
        assert!(!super::hull_clear(
            &p,
            bounds,
            Vec3::new(1.5, 0.0, 0.0),
            Quat::IDENTITY
        ));
        // ...nor turned so its nose reaches it.
        let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        assert!(!super::hull_clear(
            &p,
            bounds,
            Vec3::new(-1.0, 0.0, 0.0),
            turned
        ));
    }

    // 0x824333E0, 0x82442D00, 0x824432E0: the right stick's press raises
    // her scope and lowers it; a reload starting, or the gun changed,
    // lowers it; aiming alone does not raise it.
    #[test]
    fn the_scope_comes_up_and_down_on_its_press() {
        use m2_engine::binocular_camera::ZoomParams;
        let a = ZoomParams {
            start: 4.0,
            min: 2.0,
            max: 8.0,
            rate: 2.0,
            continuous: false,
        };
        let b = ZoomParams { start: 2.0, ..a };
        assert_eq!(
            scope_next(Some(a), None, false, true, false),
            ScopeNext::Keep
        );
        assert_eq!(
            scope_next(Some(a), None, true, true, false),
            ScopeNext::Up(a)
        );
        assert_eq!(
            scope_next(Some(a), None, true, false, false),
            ScopeNext::Keep
        );
        assert_eq!(scope_next(None, None, true, true, false), ScopeNext::Keep);
        assert_eq!(
            scope_next(Some(a), Some(a), false, true, false),
            ScopeNext::Keep
        );
        assert_eq!(
            scope_next(Some(a), Some(a), true, true, false),
            ScopeNext::Down
        );
        assert_eq!(
            scope_next(Some(a), Some(a), false, true, true),
            ScopeNext::Down
        );
        assert_eq!(
            scope_next(Some(b), Some(a), false, true, false),
            ScopeNext::Down
        );
        assert_eq!(
            scope_next(None, Some(a), false, true, false),
            ScopeNext::Down
        );
        assert_eq!(
            scope_next(Some(a), Some(a), false, false, false),
            ScopeNext::Down
        );
    }

    // A retry load takes the wrecks' chunks with the rest of the
    // transients: the debris manager's pieces carry the transients' flag
    // (`Debris_Activate` 0x82209B40) and its pools are emptied
    // (0x8220A838) by `World_RemoveTransients` 0x82211670.
    #[test]
    fn a_retry_load_takes_the_wrecks_chunks() {
        use m2_math::glam::Vec3;
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut game = super::Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::new(0.0, 5.0, -10.0), Vec3::ZERO),
        );
        let chunk = crate::scene::Chunk {
            model: 0x1234,
            at: Vec3::ZERO,
            velocity: Vec3::ZERO,
            axis: Vec3::Y,
            angle: 0.0,
            spin: 0.0,
            age: 1.0,
            lasts: 20.0,
        };
        game.scene.chunks = vec![chunk; 3];
        game.reset_for_load();
        assert!(game.scene.chunks.is_empty());
    }

    // A pursuit on: no new passers-by, whatever the zone wants (0x82266090).
    #[test]
    fn no_passers_by_come_out_during_a_pursuit() {
        let zone = m2_engine::population::DensityZone {
            entity: 1,
            name: "z".into(),
            layer: 0,
            static_layer: true,
            outline: Vec::new(),
            vehicles: 6,
            people: 8,
            vehicle_list: 0,
            people_list: 0,
            priority: 0,
            faction: 0,
        };
        assert_eq!(super::walker_cap(Some(&zone), false), 8);
        assert_eq!(super::walker_cap(Some(&zone), true), 0);
        assert_eq!(
            super::walker_cap(None, false),
            m2_engine::road_population::DEFAULT_WANTED as usize
        );
    }

    // The bed test's log line says where a load stands in the vehicle's
    // space and which limits it is outside, as `within_bed` judges it.
    #[test]
    fn the_bed_test_report_names_the_limits_a_load_is_outside() {
        let bounds = (Vec3::new(-1.0, 0.0, -3.0), Vec3::new(1.0, 2.0, 3.0));
        let bed = Vec3::new(0.0, 1.0, -1.0);
        let place = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let on = Vec3::new(10.5, 1.5, 0.0);
        assert!(within_bed(place, bounds, bed, on));
        assert!(bed_test_report(Some(place), bounds, Some(bed), on).ends_with("on the bed"));
        let off = Vec3::new(12.0, 2.5, 0.0);
        assert!(!within_bed(place, bounds, bed, off));
        assert!(
            bed_test_report(Some(place), bounds, Some(bed), off).ends_with("outside x, over"),
            "{}",
            bed_test_report(Some(place), bounds, Some(bed), off)
        );
        assert!(bed_test_report(None, bounds, Some(bed), off).contains("passes"));
    }

    // Out of a vehicle that died under her: 10 m/s at 45 degrees, 7.07
    // out from its origin towards her and 7.07 up (0x82428EA0, the live
    // values); along +Z right over it.
    #[test]
    fn a_death_exit_launches_her_away_from_the_vehicle_at_45_degrees() {
        let h = 10.0 * std::f32::consts::FRAC_PI_4.cos();
        let v = death_launch(Vec3::new(1.0, 5.0, 1.0), Vec3::new(4.0, 7.0, 5.0));
        assert!((v - Vec3::new(0.6 * h, h, 0.8 * h)).length() < 1e-4, "{v}");
        assert!((v.with_y(0.0).length() - 7.071).abs() < 1e-3);
        let over = death_launch(Vec3::ZERO, Vec3::Y * 2.0);
        assert!((over - Vec3::new(0.0, h, h)).length() < 1e-4, "{over}");
    }
    use std::collections::HashMap;

    // Goods standing on a scripts' vehicle's bed lose their collision as
    // soon as the vehicle is placed, before it steps (OilCon020: the El
    // Grande's first step met its 20 crates and spun it round under them).
    // A vehicle the scripts don't hold, or goods off its bed, keep theirs.
    #[test]
    fn goods_on_a_placed_vehicles_bed_lose_their_collision_before_it_steps() {
        use m2_engine::{CollisionShape, StaticKey};
        use m2_math::glam::{Quat, Vec3};
        let mut physics = m2_engine::Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        physics.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let model = || {
            let mut m = crate::npc::tests::empty_model();
            m.bounds = (Vec3::new(-1.0, 0.0, -2.5), Vec3::new(1.0, 2.0, 2.5));
            m
        };
        let mut vehicle = |at: Vec3, guid: Option<u32>| {
            let mut v = crate::scene::ParkedVehicle {
                spec: crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()),
                model: model(),
                id: None,
                wrecked: false,
                guid,
                spot: None,
                crew: Vec::new(),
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
            };
            assert!(super::place(
                &mut physics,
                &mut v,
                at,
                0.0,
                super::Put::Authored(Quat::IDENTITY)
            ));
            v
        };
        let held = vehicle(Vec3::ZERO, Some(0xfa056));
        let free = vehicle(Vec3::new(20.0, 0.0, 0.0), None);
        let mut props = Props::default();
        let crate_ = CollisionShape::cuboid(Vec3::splat(0.3));
        // On the held one's bed, off it to the side, and on the free one's.
        for (e, at) in [
            (1, Vec3::new(0.3, 0.9, -1.0)),
            (2, Vec3::new(4.0, 0.3, 0.0)),
            (3, Vec3::new(20.3, 0.9, -1.0)),
        ] {
            props.show_for_test(e, at);
            physics.add_static(StaticKey::Entity(e), &crate_, at, Quat::IDENTITY);
        }
        let bed = Some(Vec3::new(0.0, 1.2, -1.0));
        hold_goods_on_beds(&mut physics, &mut props, &[held, free], &[bed, bed]);
        assert!(!physics.has_static(StaticKey::Entity(1)));
        assert!(physics.has_static(StaticKey::Entity(2)));
        assert!(physics.has_static(StaticKey::Entity(3)));
    }

    // Goods that came in as bodies of their own before their vehicle
    // (issue 1642) give them up as it is placed, where they were authored:
    // left in play, its hull threw them out from under itself and they
    // rode from there.
    #[test]
    fn body_goods_on_a_placed_vehicles_bed_stay_where_they_were_authored() {
        use m2_engine::{CollisionShape, StaticKey};
        use m2_math::glam::{Quat, Vec3};
        let mut physics = m2_engine::Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        physics.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        // On its bed, inside its hull: there before the vehicle is.
        let authored = Vec3::new(0.3, 1.2, -1.0);
        let mut props = Props::default();
        props.show_body_for_test(&mut physics, 1, authored);
        physics.step(1.0 / 60.0);
        let mut model = crate::npc::tests::empty_model();
        model.bounds = (Vec3::new(-1.0, 0.0, -2.5), Vec3::new(1.0, 2.0, 2.5));
        let mut v = crate::scene::ParkedVehicle {
            spec: crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()),
            model,
            id: None,
            wrecked: false,
            guid: Some(0xfa056),
            spot: None,
            crew: Vec::new(),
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
        };
        assert!(super::place(
            &mut physics,
            &mut v,
            Vec3::ZERO,
            0.0,
            super::Put::Authored(Quat::IDENTITY)
        ));
        let id = v.id.expect("placed");
        let bed = Some(Vec3::new(0.0, 1.2, -1.0));
        let vehicles = [v];
        for _ in 0..60 {
            hold_goods_on_beds(&mut physics, &mut props, &vehicles, &[bed]);
            physics.step(1.0 / 60.0);
        }
        for e in props.bodies_standing_near(&physics, Vec3::ZERO, 20.0) {
            props.follow_body(&physics, e);
        }
        let now = props.centre(1).expect("shown");
        assert!(now.distance(authored) < 0.01, "moved to {now}");
        assert!(props.load(&mut physics, 1, (0, id)));
        let riding = props.cargo_riding_now(&physics);
        assert!(riding[0].2.distance(authored) < 0.01, "{}", riding[0].2);

        // One thrown onto the bed from off it keeps its body, though the
        // prop has followed it there, as [`knock_loose`] has it.
        props.show_body_for_test(&mut physics, 2, Vec3::new(6.0, 0.5, 0.0));
        let body = |props: &Props| {
            props
                .as_bodies()
                .find(|&(e, _)| e == 2)
                .map(|(_, ids)| ids[0])
        };
        let over_bed = Vec3::new(-0.5, 1.5, -1.0);
        let thrown = body(&props).expect("a body");
        physics.move_debris(thrown, m2_math::glam::Mat4::from_translation(over_bed));
        props.follow_body(&physics, 2);
        hold_goods_on_beds(&mut physics, &mut props, &vehicles, &[bed]);
        assert_eq!(body(&props), Some(thrown));
    }

    // A layer's parked vehicle is put as authored: where and as turned as
    // its `Transform` says (here a little tilted, 0.05 m over the ground),
    // with no fit to the ground and no drop; a script's where it said,
    // upright at its yaw; one with neither rests on the ground and is let
    // go DROP over it.
    // The turret her seat aimed is let go when she leaves it and turns back
    // to centre, then rests; while she aims it, it is not let go
    // (Turret_Step 0x82275608, flag 0x20).
    #[test]
    fn a_turret_she_lets_go_turns_back_to_centre() {
        use m2_engine::seats::TurretRecord;
        use m2_engine::vehicle::Aimer;
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        spec.aimers = vec![Aimer {
            record: TurretRecord {
                name: 1,
                bone_yaw: None,
                bone_pitch: None,
                yaw: (-1.5, 1.5),
                yaw_speed: 1.0,
                pitch: (-0.2, 0.5),
                pitch_speed: 1.0,
            },
            yaw_nodes: Vec::new(),
            pitch_nodes: Vec::new(),
            yaw_pivot: None,
            pitch_pivot: None,
        }];
        let mut v = vec![crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: None,
            spot: None,
            crew: Vec::new(),
            turret: 0.0,
            hijack_nodes: Vec::new(),
            door_turns: Vec::new(),
            gun: 0.0,
            aims: vec![(1.0, 0.4)],
            fake_wheels: None,
            rolled: 0.0,
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
        }];
        let dt = 1.0 / 60.0;
        let mut last = None;
        let mut motion = std::collections::HashMap::new();
        // She aims it: it stays where she put it.
        super::release_turrets(&mut v, &mut motion, &mut last, Some((0, 0)), dt);
        assert_eq!(v[0].aims[0], (1.0, 0.4));
        // She gets out: a second at 1 rad/s brings the yaw home.
        let mut steps = 0;
        loop {
            super::release_turrets(&mut v, &mut motion, &mut last, None, dt);
            steps += 1;
            if !motion[&0].centring[0] {
                break;
            }
            assert!(steps < 600, "{:?}", v[0].aims);
        }
        assert!((60..=120).contains(&steps), "{steps}");
        assert!(v[0].aims[0].0.abs() < 1e-6 && v[0].aims[0].1.abs() < 1e-3);
        // At rest it stays at rest.
        super::release_turrets(&mut v, &mut motion, &mut last, None, dt);
        assert!(!motion[&0].centring[0]);
    }

    #[test]
    fn a_layer_vehicle_is_placed_as_authored_a_scripts_where_it_said() {
        use m2_math::glam::{Quat, Vec3};
        let mut physics = m2_engine::Physics::new();
        let ground = m2_engine::CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        physics.add_static(
            m2_engine::StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let parked = || crate::scene::ParkedVehicle {
            spec: crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default()),
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: None,
            spot: None,
            crew: Vec::new(),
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
        };
        let turn = Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.03);
        let at = Vec3::new(3.0, 0.05, -2.0);
        let mut v = parked();
        assert!(super::place(
            &mut physics,
            &mut v,
            at,
            0.7,
            super::Put::Authored(turn)
        ));
        let m = physics.vehicle_transform(v.id.unwrap()).unwrap();
        let (_, r, p) = m.to_scale_rotation_translation();
        assert!(p.distance(at) < 1e-3, "{p}");
        assert!(r.angle_between(turn) < 1e-3);
        // Nothing under it within reach: it waits.
        let mut high = parked();
        assert!(!super::place(
            &mut physics,
            &mut high,
            at + Vec3::Y * 10.0,
            0.0,
            super::Put::Authored(turn)
        ));
        assert!(high.id.is_none());
        // Nor once all has loaded, with no ground under it.
        let up = super::Put::Raised(turn);
        let off = Vec3::new(500.0, 10.0, 500.0);
        assert!(!super::place(&mut physics, &mut high, off, 0.0, up));
        // Nor with the ground further down than one is let fall.
        let far = at + Vec3::Y * (super::RAISED_OVER + 0.5);
        assert!(!super::place(&mut physics, &mut high, far, 0.0, up));
        let over = at + Vec3::Y * 5.0;
        // Over dry ground it is put where its layer has it.
        assert!(super::place(&mut physics, &mut high, over, 0.0, up));
        let m = physics.vehicle_transform(high.id.unwrap()).unwrap();
        assert!(m.w_axis.truncate().distance(over) < 1e-3, "{m}");
        // One with no authored turn: on the ground, let go DROP over its
        // rest.
        let mut s = parked();
        assert!(super::place(
            &mut physics,
            &mut s,
            Vec3::new(-10.0, 5.0, 0.0),
            0.0,
            super::Put::Rest
        ));
        let y = physics.vehicle_transform(s.id.unwrap()).unwrap().w_axis.y;
        let rest = s.spec.ride_height();
        assert!(
            (y - (rest + super::DROP)).abs() < 0.05,
            "{y} against {rest}"
        );
        // A script's: exactly where it said, upright at its yaw, even 0.4 m
        // up; with no ground anywhere under it, it waits.
        let mut g = parked();
        let said = Vec3::new(10.0, 0.4, 5.0);
        assert!(super::place(
            &mut physics,
            &mut g,
            said,
            1.2,
            super::Put::Given
        ));
        let (_, r, p) = physics
            .vehicle_transform(g.id.unwrap())
            .unwrap()
            .to_scale_rotation_translation();
        assert!(p.distance(said) < 1e-3, "{p}");
        assert!(r.angle_between(Quat::from_rotation_y(1.2)) < 1e-3);
        let mut off = parked();
        assert!(!super::place(
            &mut physics,
            &mut off,
            Vec3::new(500.0, 0.4, 500.0),
            0.0,
            super::Put::Given
        ));
        // Nor is a layer's dropped into the sea, all round it loaded.
        physics.set_water(0.5);
        assert!(!super::place(&mut physics, &mut off, over, 0.0, up));
    }

    // The bail-out prompt's height (0x8242FA70): the lesser of the height
    // over the ground or water and the 20 m ray's.
    #[test]
    fn a_helicopter_s_height_is_the_lesser_of_its_two() {
        use super::heli_height;
        // 30 m over the ground, over a roof 12 m down.
        assert_eq!(heli_height(Some(0.0), None, 30.0, Some(12.0)), 12.0);
        // Over the sea, deeper than the ground.
        assert_eq!(heli_height(Some(-10.0), Some(0.0), 8.0, None), 8.0);
        // Nothing under it within 20 m: its height over the ground.
        assert_eq!(heli_height(Some(5.0), None, 45.0, None), 40.0);
    }

    // JetCon001's sunk jeep (2026-12-17): its exit at y -46.7 with the sea
    // bed at -46.2 is 0.5 m under the ground, not over nothing. An exit
    // further under is put up on the terrain, not on a roof over it.
    #[test]
    fn an_exit_under_the_sea_bed_finds_it() {
        use super::{Physics, Vec3, above_ground, over_ground};
        use m2_engine::seats::{Leave, leave_entrance};
        use m2_engine::{CollisionShape, StaticKey};
        use m2_math::glam::Quat;
        let level = CollisionShape::mesh(
            &[
                Vec3::new(-50.0, 0.0, -50.0),
                Vec3::new(50.0, 0.0, -50.0),
                Vec3::new(50.0, 0.0, 50.0),
                Vec3::new(-50.0, 0.0, 50.0),
            ],
            &[[0, 1, 2], [0, 2, 3]],
        )
        .unwrap();
        let mut p = Physics::new();
        for (key, y) in [(StaticKey::Cell(1), -46.2), (StaticKey::Object(1), -30.0)] {
            p.add_static(key, &level, Vec3::Y * y, Quat::IDENTITY);
        }
        p.step(1.0 / 60.0);
        let sunk = Vec3::Y * -46.7;
        assert_eq!(above_ground(&p, sunk), sunk);
        let over = over_ground(&p, sunk);
        assert!(over.is_some_and(|d| (d + 0.5).abs() < 1e-3), "{over:?}");
        assert!(matches!(leave_entrance(over), Leave::Ground(_)));
        let deeper = above_ground(&p, Vec3::Y * -50.0);
        assert!((deeper.y + 46.2).abs() < 1e-3, "{deeper}");
    }

    // A rider sat inside a cab is blocked as the 360's capsule cast finds
    // her (0x8229AC90 meets the cab) and goes out at her door, outside the
    // vehicle's box; one sat over an open bed's edge is not.
    #[test]
    fn a_rider_inside_a_cab_exits_at_her_door_outside_it() {
        use m2_math::glam::{Mat4, Vec3};
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        spec.hull = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 2.0, 2.0));
        spec.bounds = spec.hull;
        spec.seat = Some(Vec3::new(0.4, 0.3, 0.5));
        spec.door = Some(Vec3::new(1.0, 0.0, 0.3));
        let none = m2_engine::Physics::new();
        assert!(super::seat_in_hull(&none, None, Mat4::IDENTITY, &spec));
        let out = super::door_out(Mat4::IDENTITY, &spec);
        let (lo, hi) = spec.bounds;
        let inside = (lo.x..=hi.x).contains(&out.x) && (lo.z..=hi.z).contains(&out.z);
        assert!(!inside, "{out}");
        assert!(out.x > hi.x + 0.5, "{out}");
        // A seat well clear of the box (a bike's, out over its side).
        spec.seat = Some(Vec3::new(2.0, 2.5, 0.0));
        assert!(!super::seat_in_hull(&none, None, Mat4::IDENTITY, &spec));
    }

    /// A covered jeep she drives has no crosshair, by the way the HUD
    /// picks it; a gun jeep, a tank under a texture's label with a bare
    /// variant, and a vehicle no template describes have theirs, while
    /// they stand. Synthetic templates.
    #[test]
    fn a_vehicle_without_a_gun_has_no_crosshair() {
        let mut db = crate::combat::tests::gun_templates(&[
            ("Jeep Gun", 1, Some(600.0), true),
            ("Jeep Softtop", 1, None, false),
            ("Tank (Bare)", 2, None, false),
            ("Tank (Full)", 2, Some(45.0), true),
        ]);
        let gun = crate::combat::tests::gun(1, 300, false);
        db.arms.weapons.insert(1, gun);
        for (kind, label, model, shown) in [
            ("car", "Jeep Softtop", 1, false),
            // Its gun is its gunner's (playtest item 31).
            ("car", "Jeep Gun", 1, false),
            ("tank", "Tank (Full)", 2, true),
            ("tank", "vz_veh_tank", 2, true),
            ("tank", "vz_veh_other", 3, true),
        ] {
            let spec = crate::combat::tests::from_templates(&db, kind, label, model);
            assert!(spec.muzzle.is_some(), "{label}: a muzzle alone is no gun");
            let mut physics = m2_engine::Physics::default();
            let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            physics.step(1.0 / 60.0);
            let mut vehicles = vec![crate::scene::tests::parked(None, None)];
            vehicles[0].spec = spec;
            vehicles[0].id = Some(id);
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            let people = crate::npc::People::default();
            let at = |v: &[ParkedVehicle], p: &Player, on_foot| {
                super::crosshair_point(&physics, &people, v, (p, 0), on_foot, None)
            };
            p.landed = true;
            assert!(at(&vehicles, &p, true).is_some(), "on foot");
            assert!(at(&vehicles, &p, false).is_none(), "flying the camera");
            p.driving = Some(0);
            assert_eq!(at(&vehicles, &p, true).is_some(), shown, "{label}");
            let gunner = super::crosshair_point(&physics, &people, &vehicles, (&p, 1), true, None);
            assert_eq!(gunner.is_some(), label == "Jeep Gun", "{label}'s gunner");
            vehicles[0].wrecked = true;
            assert!(at(&vehicles, &p, true).is_none(), "{label} wrecked");
        }
    }

    /// The sky gets no time with the PDA open: a light the scripts set comes
    /// after it.
    #[test]
    fn the_sky_waits_for_the_pda() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        std::sync::Arc::get_mut(&mut world.index)
            .unwrap()
            .atmosphere = Some(m2_engine::atmosphere::Atmosphere::neutral());
        scene.world = Some(world);
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let light = ScriptAtmosphere {
            edits: Vec::new(),
            interpolate: 0.0,
            restore: None,
        };
        game.script_lights.push((0.5, light));
        for (open, waiting) in [(true, 1), (false, 0)] {
            game.support.pda = open;
            for _ in 0..60 {
                game.step(Intent::default(), 1.0 / 60.0);
            }
            assert_eq!(game.script_lights.len(), waiting, "open: {open}");
        }
    }

    /// The reticle at an emplaced gun is on what the gun points at, held
    /// within its turn, also with her own weapons put away; off it, on foot,
    /// only with a weapon in her hands.
    #[test]
    fn the_crosshair_follows_the_gun_she_mans_and_her_hands() {
        let physics = m2_engine::Physics::default();
        let people = crate::npc::People::default();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.landed = true;
        let gun = crate::combat::tests::gun(2, 100, false);
        let mut m = crate::mounted_gun_check::manned(1, gun, 3);
        m.pivot = Vec3::new(50.0, 1.0, 0.0);
        // It turns no further than 0.1 rad off +x; she looks along +z.
        m.facing = std::f32::consts::FRAC_PI_2;
        m.yaw = (-0.1, 0.1);
        let at = |p: &Player, m| super::crosshair_point(&physics, &people, &[], (p, 0), true, m);
        let aimed = at(&p, Some(&m)).expect("a reticle at the gun");
        let along = (aimed - m.pivot).normalize();
        assert!(along.x > 0.9, "along the gun: {along}");
        assert!(at(&p, None).is_some(), "her own weapon in hand");
        p.holstered = true;
        assert!(at(&p, None).is_none(), "nothing in her hands");
        assert!(at(&p, Some(&m)).is_some(), "the gun's own");
        p.holstered = false;
        assert!(at(&p, None).is_some(), "hers again");
    }

    /// The log tells of a vehicle's guns the first time she takes a seat:
    /// once a label and model, the soft-top's apart from the gun jeep's.
    #[test]
    fn the_log_names_a_vehicles_guns_once() {
        let db = crate::combat::tests::gun_templates(&[
            ("Jeep Gun", 1, Some(600.0), true),
            ("Jeep Softtop", 1, None, false),
        ]);
        let mut told = std::collections::HashSet::new();
        let mut line = |label: &str| {
            let spec = crate::combat::tests::from_templates(&db, "car", label, 1);
            super::first_seat_line(&mut told, &db, &spec)
        };
        let gun = line("Jeep Gun").unwrap();
        assert!(gun.contains("template Jeep Gun (80000001); given"), "{gun}");
        assert!(gun.ends_with("crosshair: yes"), "{gun}");
        let bare = line("Jeep Softtop").unwrap();
        assert!(
            bare.contains("template Jeep Softtop (80000002); refused"),
            "{bare}"
        );
        assert!(bare.ends_with("crosshair: no"), "{bare}");
        let texture = line("vz_veh_jeep").unwrap();
        assert!(texture.contains("none of that name; refused"), "{texture}");
        assert_eq!(line("Jeep Gun"), None);
        assert_eq!(line("Jeep Softtop"), None);
    }

    // Riding seated, no weapon is drawn in her hands: none fires either.
    #[test]
    fn seated_as_a_passenger_she_fires_nothing() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let pulled = crate::combat::Trigger {
            fire: true,
            throw: true,
            support: true,
            ..Default::default()
        };
        assert!(super::trigger_allowed(&p, false, true, pulled).fire);
        p.seated = true;
        let t = super::trigger_allowed(&p, false, true, pulled);
        assert!(!t.fire && !t.throw && t.support);
        assert!(
            super::trigger_allowed(&p, true, true, pulled).fire,
            "an emplaced gun she mans fires"
        );
        p.driving = Some(0);
        assert!(
            super::trigger_allowed(&p, false, true, pulled).fire,
            "driving"
        );
    }

    // Play of 2026-12-24: her exit clip ended beside the helicopter, but
    // under its rotor, so she was put 7.5 m off. The rotor is in the
    // model's box, not in its body.
    #[test]
    fn under_a_rotor_is_not_on_the_helicopter() {
        use m2_math::glam::Vec3;
        let corners = |lo: Vec3, hi: Vec3| -> Vec<Vec3> {
            (0..8)
                .map(|k| {
                    let pick = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                    Vec3::new(
                        pick(1, lo.x, hi.x),
                        pick(2, lo.y, hi.y),
                        pick(4, lo.z, hi.z),
                    )
                })
                .collect()
        };
        let parked = |spec, id| crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: Some(id),
            wrecked: false,
            guid: None,
            spot: None,
            crew: Vec::new(),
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
        };
        let put_up = |kind: &str, body: (Vec3, Vec3), bounds: (Vec3, Vec3)| {
            let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
            spec.kind = kind.into();
            spec.bounds = bounds;
            spec.shapes = vec![corners(body.0, body.1)].into();
            let mut physics = m2_engine::Physics::new();
            let id = physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
            physics.step(1.0 / 600.0);
            let v = parked(spec, id);
            let at = physics.vehicle_transform(id).unwrap();
            (physics, v, at)
        };
        let rotor = (Vec3::new(-5.5, 0.0, -6.0), Vec3::new(5.5, 3.0, 5.5));
        let cabin = (Vec3::new(-1.0, 0.3, -3.0), Vec3::new(1.0, 2.2, 3.0));
        let (physics, v, at) = put_up(m2_engine::vehicle::HELICOPTER, cabin, rotor);
        let on = |p: Vec3| super::on_vehicle(&physics, &v, at, at.transform_point3(p));
        assert!(!on(Vec3::new(-1.5, 0.0, 1.4)), "beside it, under the rotor");
        assert!(on(Vec3::new(0.3, 0.0, 1.4)), "in its cabin");
        assert!(!on(Vec3::new(-9.0, 0.0, 1.4)), "well away");
        // A tank's exit clips end over its hull: still on it.
        let hull = (Vec3::new(-1.5, 0.3, -3.3), Vec3::new(1.5, 1.8, 3.3));
        let (physics, v, at) = put_up("tank", hull, (hull.0.with_y(0.0), hull.1));
        assert!(super::on_vehicle(
            &physics,
            &v,
            at,
            at.transform_point3(Vec3::new(0.5, 0.0, 0.2))
        ));
    }

    #[test]
    fn a_pickup_taken_sets_off_its_pickup_effect() {
        let mut db = m2_engine::Templates::default();
        let money = m2_assets::name_hash("global_particle_explosion_pickup_money");
        db.leavings.pickups.insert(
            1,
            m2_engine::pickup::PickupInfo {
                kind: m2_engine::pickup::CASH,
                radius: 1.0,
                ammo: None,
                rounds: 25000,
                gives: Vec::new(),
                walked: Vec::new(),
                heals: 0,
                icon: None,
                effect: Some(money),
            },
        );
        assert_eq!(super::taken_effect(&db, 1), Some(money));
        assert_eq!(super::taken_effect(&db, 2), None);
    }

    #[test]
    fn a_vehicle_without_entrances_is_not_got_into() {
        use m2_engine::seats::VehicleSeats;
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        assert!(spec.seating.is_none() && super::can_get_into(&spec));
        // A trailer by its catalogue kind.
        spec.kind = "trailer".into();
        assert!(!super::can_get_into(&spec));
        // OilCon001's Fuel Trailer: another kind, a seat, no entrance.
        spec.kind = "truck".into();
        let mut seats = VehicleSeats::default();
        spec.seating = Some(std::sync::Arc::new(seats.clone()));
        assert!(!super::can_get_into(&spec));
        seats.entrances.push(m2_engine::seats::Entrance {
            name: 1,
            hardpoint: None,
            params: m2_engine::seats::EntranceParams::default(),
        });
        spec.seating = Some(std::sync::Arc::new(seats));
        assert!(super::can_get_into(&spec));
    }

    #[test]
    fn a_shoulder_shot_stands_by_the_bases_hardpoint() {
        use super::{ShotActor, Vec3};
        // Fiona at the origin facing +z, her shot hardpoint 1.6 m up;
        // the player 2 m ahead of her.
        let mut shot = super::Shot {
            name: "OverTheShoulderLeft".into(),
            base: 1,
            target: 2,
            view: None,
            unplaced_logged: false,
        };
        assert_eq!(shot.hardpoint(), 0xa3a5_094a);
        let base = ShotActor {
            feet: Vec3::ZERO,
            facing: 0.0,
            hardpoint: Some(Vec3::new(0.0, 1.6, 0.0)),
        };
        let target = Vec3::new(0.0, 0.0, 2.0);
        shot.place(base, target);
        let (eye, at) = shot.view.unwrap();
        // The 360's offsets: 0.55 along her x, 0.53 behind, 0.3 up.
        assert!((eye - Vec3::new(0.55, 1.9, -0.53)).length() < 1e-5, "{eye}");
        // Looking to half way between them (1 m ahead of her feet), down
        // 0.4 for the level part's length.
        let look = at - eye;
        let level = Vec3::new(-0.55, 0.0, 1.53);
        let want = Vec3::new(level.x, -0.4, level.z).normalize();
        assert!((look - want).length() < 1e-5, "{look}");
        // The right one: the other side, its own hardpoint.
        shot.name = "OverTheShoulderRight".into();
        assert_eq!(shot.hardpoint(), 0xba8c_a3a8);
        shot.place(base, target);
        assert!((shot.view.unwrap().0.x + 0.55).abs() < 1e-5);
        // No hardpoint on the model: from the feet, as the engine does.
        shot.place(
            ShotActor {
                hardpoint: None,
                ..base
            },
            target,
        );
        assert!((shot.view.unwrap().0.y - 0.3).abs() < 1e-5);
    }

    #[test]
    fn the_switch_picks_the_vehicles_gun_at_the_wheel() {
        use super::{Switched, Weapon, switch_weapon};
        // Playtest 8: at the wheel the switch steps main gun, machine
        // gun, main gun; her hands are left alone.
        assert_eq!(
            switch_weapon(true, true, Weapon::Rifle, 0),
            Some(Switched::VehicleGun(1))
        );
        assert_eq!(
            switch_weapon(true, true, Weapon::Rifle, 1),
            Some(Switched::VehicleGun(0))
        );
        // On foot, her rifle and launcher.
        assert_eq!(
            switch_weapon(true, false, Weapon::Rifle, 0),
            Some(Switched::Hands(Weapon::Rpg))
        );
        assert_eq!(
            switch_weapon(true, false, Weapon::Rpg, 0),
            Some(Switched::Hands(Weapon::Rifle))
        );
        assert_eq!(switch_weapon(false, true, Weapon::Rifle, 0), None);
    }

    // Put out, they stand beside the vehicle: a foe to fight, others to run.
    #[test]
    fn those_put_out_stand_beside_the_vehicle() {
        let mut physics = Physics::new();
        let mut v = crate::hijack::tests::truck(0x50, &[]);
        let id = physics.add_vehicle(&v.spec, Vec3::new(10.0, 0.0, 5.0), 0.0);
        physics.step(1.0 / 60.0);
        v.id = Some(id);
        let mut people = crate::npc::People::default();
        people.set_hostile(["Vza"].into_iter().collect());
        for who in ["VZ Heavy", "Civ Driver"] {
            people.add_kind(crate::npc::tests::kind(who, true));
        }
        let out = ["VZ Heavy", "Civ Driver"].map(|who| (who.to_owned(), Some(1)));
        let her = Vec3::new(10.0, 0.0, 5.0);
        super::put_out(&mut people, &[], &v, &physics, 0, out.into(), her);
        assert_eq!(people.npcs.len(), 2);
        let at = physics.vehicle_transform(id).unwrap();
        for n in &people.npcs {
            let p = at.inverse().transform_point3(n.character.position);
            let (lo, hi) = v.spec.bounds;
            assert!(p.x < lo.x || p.x > hi.x, "outside its hull: {p}");
            assert!(p.length() < 10.0, "beside it: {p}");
        }
        assert!(people.npcs[0].soldier && !people.npcs[0].flees());
        assert!(!people.npcs[1].soldier && people.npcs[1].flees());
    }

    #[test]
    fn a_crew_has_a_driver_by_its_seat() {
        let seat = |s: &str| (s.to_owned(), "VZ Tank Commander".to_owned());
        assert!(super::has_driver(&[seat("Gunner"), seat("seat_driver")]));
        assert!(!super::has_driver(&[seat("Gunner")]));
    }

    /// Someone put out of a vehicle of each of `entities`, all standing
    /// together at `at`, she at the origin.
    fn game_with_people_put_out(entities: &[u32], at: Vec3) -> Game {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.scene.player = Some(crate::player::Player::new(0.0, 0.0, 0.0, None));
        let people = &mut game.scene.people;
        people.add_kind(crate::npc::tests::kind("VZ Heavy", true));
        let mut physics = Physics::new();
        for &e in entities {
            let spec = crate::npc::tests::tank(Default::default());
            let id = physics.add_vehicle(&spec, at, 0.0);
            let mut v = crate::traffic::tests::parked(spec, id, e);
            v.spot = Some((e, at, 0.0));
            let out = vec![("VZ Heavy".to_owned(), Some(1))];
            super::put_out(people, &[], &v, &physics, 0, out, at);
        }
        for n in &mut people.npcs {
            n.character.position = at;
        }
        game
    }

    /// A braking car someone else drives is not heard braking, a tank is
    /// (0x823696E8, 0x82369518).
    #[test]
    fn traffic_is_heard_braking_only_on_tracks() {
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut world = World::by_hand(m2_engine::WorldIndex::default()).unwrap();
        let mut vehicles = Vec::new();
        for (i, tracked) in [false, true].into_iter().enumerate() {
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.tracked = tracked;
            let at = Vec3::X * 20.0 * i as f32;
            let id = world.physics.add_vehicle(&spec, at, 0.0);
            let brake = VehicleControls {
                brake: true,
                ..Default::default()
            };
            world.physics.drive(id, brake);
            assert!(world.physics.vehicle_braking(id));
            game.scene.engine_sets.insert(spec.model, 5);
            let mut v = crate::traffic::tests::parked(spec, id, i as u32);
            v.crew = vec![("Driver".to_owned(), "VZ Heavy".to_owned())];
            vehicles.push(v);
        }
        game.scene.vehicles = vehicles;
        game.scene.world = Some(world);
        let heard = game.others_engines(Vec3::ZERO);
        let braking: Vec<_> = heard.iter().map(|h| (h.id, h.braking)).collect();
        assert_eq!(braking, [(0, false), (1, true)]);
    }

    fn sent(game: &mut Game, kind: crate::pursuers::Kind) -> u32 {
        let arrival = m2_engine::road_ring::Arrival {
            at: Vec3::ZERO,
            facing: Vec3::Z,
            velocity: Vec3::ZERO,
        };
        game.pursuers.send(kind, "Vza", "x".into(), arrival)
    }

    // Play test: a soldier no spawn of the layers' stands for dropped
    // nothing. Put out of a vehicle and killed, he drops the gun in his
    // hands and not what else he carries (0x8228F170).
    #[test]
    fn one_put_out_of_a_vehicle_drops_his_gun_and_only_that() {
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        for (id, name) in [(1, "VZ Heavy"), (2, "RPG"), (3, "Pistol")] {
            db.names.insert(id, name.to_owned());
        }
        db.equipment.insert(1, vec![3, 2]);
        db.primaries.insert(1, 2);
        for id in [2, 3] {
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
        game.scene.world = Some(World::by_hand(index).unwrap());
        let people = &mut game.scene.people;
        people.set_hostile(["Vza"].into_iter().collect());
        let at = Vec3::new(5.0, 0.0, 0.0);
        assert!(people.put_out("VZ Heavy", Some(1), None, at, Vec3::ZERO));
        let n = people.npcs.last_mut().unwrap();
        assert!(n.soldier && n.spawn.is_none());
        n.hurt(1000.0, Vec3::ZERO);
        game.drop_pickups();
        let left: Vec<_> = (game.scene.flights.pickups().iter())
            .map(|p| p.what.template)
            .collect();
        assert_eq!(left, [2]);
        // Once.
        game.drop_pickups();
        assert_eq!(game.scene.flights.pickups().len(), 1);
    }

    // Review: a faction's soldier who did not fight her (neutral, or fooled
    // by her disguise) left nothing on dying on foot. The 360 asks only
    // that he is no player (0x8228F170), and the `Soldier` script counts
    // every death of its templates.
    #[test]
    fn a_soldier_who_does_not_fight_her_leaves_his_things_too() {
        const SMALL: u32 = 8;
        for (hostile, disguise) in [(false, None), (true, Some("Vza")), (true, None)] {
            let mut game = game_with_people_put_out(&[], Vec3::ZERO);
            (game.combat.grenades, game.combat.hp) = (9, 100.0);
            let mut index = m2_engine::WorldIndex::default();
            let db = &mut index.template_db;
            for (id, name) in [(1, "VZ Heavy"), (2, "Rifle"), (3, "Left"), (7, "Civilian")] {
                db.names.insert(id, name.to_owned());
            }
            db.names.insert(SMALL, crate::drops::SMALL.to_owned());
            db.primaries.insert(1, 2);
            db.leavings.soldiers.insert(1);
            db.leavings.spawns.insert(1, vec![3]);
            for id in [2, 3, SMALL] {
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
            game.scene.world = Some(World::by_hand(index).unwrap());
            let people = &mut game.scene.people;
            people.set_hostile(hostile.then_some("Vza").into_iter().collect());
            people.disguised_as = disguise;
            let fall = |game: &mut Game, who: Option<&str>| {
                let people = &mut game.scene.people;
                let at = Vec3::new(5.0, 0.0, 0.0);
                assert!(people.put_out("VZ Heavy", Some(1), None, at, Vec3::ZERO));
                let n = people.npcs.last_mut().unwrap();
                assert_eq!(n.soldier, hostile && disguise.is_none());
                n.template = who.map(str::to_owned);
                n.hurt(1000.0, Vec3::ZERO);
                let was = game.scene.flights.pickups().len();
                game.drop_pickups();
                (game.scene.flights.pickups()[was..].iter())
                    .map(|p| p.what.template)
                    .collect::<Vec<_>>()
            };
            // Neither a civilian nor, unless they fought her, one of no
            // known template counts toward the third soldier's pickup.
            assert_eq!(fall(&mut game, Some("Civilian")), []);
            if !hostile || disguise.is_some() {
                assert_eq!(fall(&mut game, None), []);
            }
            for left in [&[3, 2][..], &[3, 2], &[3, 2, SMALL]] {
                assert_eq!(fall(&mut game, Some("VZ Heavy")), left);
            }
        }
    }

    /// The car that takes a slot is not sunk, nor a wreck smoking, because
    /// the one before it was.
    #[test]
    fn a_reused_slot_forgets_its_last_vehicle() {
        let mut game = game_with_people_put_out(&[1], Vec3::ZERO);
        game.scene.vehicles = vec![crate::scene::tests::parked(None, Some(7))];
        game.scene.people.npcs[0].board_to = Some((0, Vec3::X));
        game.sunk.insert(0);
        game.in_water.insert(0, 1.0);
        game.last_vehicle = Some(0);
        game.combat.turret_motion.entry(0).or_default();
        game.combat.settle_crew_for_test(0);
        game.step(Intent::default(), 1.0 / 60.0);
        assert!(game.vehicle_in_water(0), "still the same one");
        assert_eq!(game.combat.crews_on_her(), [0]);
        assert_eq!(game.combat.gun_states_for_test(), 5);
        assert!(game.scene.people.npcs[0].board_to.is_some());
        (game.stow, game.aimed) = (Some((0, 1)), Some((0, 0)));
        game.scene.vehicles[0].leave();
        game.scene
            .fill_slot_for_test(crate::scene::tests::parked(None, Some(8)));
        game.step(Intent::default(), 1.0 / 60.0);
        assert!(!game.vehicle_in_water(0) && game.last_vehicle.is_none());
        assert!(game.combat.turret_motion.is_empty());
        assert!(game.combat.crews_on_her().is_empty(), "its foe is its own");
        assert_eq!(game.combat.gun_states_for_test(), 0);
        assert!(game.scene.people.npcs[0].board_to.is_none());
        assert!(game.stow.is_none() && game.aimed.is_none());
    }

    /// A vehicle's gunners aim by their own templates' values, which play
    /// takes from the world's data once she stands in it.
    #[test]
    fn play_gives_the_gunners_their_templates_accuracy() {
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        game.scene.player.as_mut().unwrap().landed = true;
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        db.names.insert(1, "Allied Soldier".to_owned());
        let his = m2_engine::ai::AiProfile {
            accuracy: 0.9,
            honorable: 0.75,
            ..Default::default()
        };
        db.ai.insert(1, his);
        game.scene.world = Some(World::by_hand(index).unwrap());
        game.step(Intent::default(), 1.0 / 60.0);
        assert_eq!(
            game.combat.rider_aims.get("allied soldier"),
            Some(&(0.9, 0.75))
        );
    }

    /// The goods on a truck's bed are not aboard the car that takes its
    /// slot, though no body or bed of that car can say so: they lie where
    /// they are, and a hop of the car's leaves them there. Those of another
    /// slot ride on. Nor does the car push the plants as the last one's
    /// rotor did.
    #[test]
    fn a_reused_slot_carries_none_of_the_last_ones_goods() {
        use m2_math::glam::Mat4;
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        game.scene.vehicles = vec![
            crate::scene::tests::parked(None, Some(7)),
            crate::scene::tests::parked(None, Some(9)),
        ];
        let mut world = World::by_hand(m2_engine::WorldIndex::default()).unwrap();
        let (at, other) = (Vec3::new(30.0, 50.0, 0.0), Vec3::new(60.0, 50.0, 0.0));
        let props = &mut game.scene.props;
        props.ride_for_test(&mut world.physics, 0x51, 0, at);
        props.ride_for_test(&mut world.physics, 0x52, 1, other);
        let push = props.rotor_pushes.entry(0).or_default();
        push.step(&mut props.foliage, at, 1.0);
        let push = push.id.expect("it pushes");
        game.scene.world = Some(world);
        game.step(Intent::default(), 1.0 / 60.0);
        assert!(game.scene.props.carrying(0), "still the same one");
        game.scene.vehicles[0].leave();
        game.scene
            .fill_slot_for_test(crate::scene::tests::parked(None, Some(8)));
        game.step(Intent::default(), 1.0 / 60.0);
        let Scene { props, world, .. } = &mut game.scene;
        let physics = &mut world.as_mut().unwrap().physics;
        assert!(!props.carrying(0) && props.carrying(1));
        assert!(props.cargo_pieces(0).is_empty());
        assert!(props.is_cargo(0x51), "it lies there still");
        let place = |props: &Props, physics: &Physics| {
            let all = props.cargo_riding_now(physics);
            all.iter().find(|c| c.0 == 0x51).map(|c| c.2).unwrap()
        };
        let was = place(props, physics);
        assert!(was.distance(at) < 1.0, "{was}");
        let hop = Mat4::from_translation(Vec3::X * 100.0);
        props.shift_cargo(physics, 0, Mat4::IDENTITY, hop);
        assert_eq!(place(props, physics), was);
        assert!(props.rotor_pushes.is_empty() && props.foliage.get_mut(push).is_none());
    }

    /// A pursuit's car she takes and leaves is steered by its AI as it was
    /// before, though the pursuit owns it all along (the review of issue
    /// 1752: it kept the player's halved steering).
    #[test]
    fn a_pursuits_car_she_took_and_left_is_its_ais_again() {
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let taken = sent(&mut game, crate::pursuers::Kind::Car);
        game.pursuers
            .commandeer(0x77, "Vza", "x".into(), Vec3::ZERO);
        let mut physics = Physics::new();
        let mut spec = crate::npc::tests::tank(Default::default());
        (spec.kind, spec.tracked) = ("car".to_owned(), false);
        for (k, e) in [taken, 0x77].into_iter().enumerate() {
            let at = Vec3::X * 20.0 * k as f32;
            let id = physics.add_vehicle(&spec, at, 0.0);
            let mut v = crate::traffic::tests::parked(spec.clone(), id, e);
            v.spot = Some((e, at, 0.0));
            assert!(game.pursuers.owns(e));
            game.scene.vehicles.push(v);
        }
        let vehicles = &game.scene.vehicles;
        let aboard = |p: &Physics| [0, 1].map(|i| p.player_aboard(vehicles[i].id.unwrap()));
        let steer = m2_engine::VehicleControls {
            steer: 0.4,
            ..Default::default()
        };
        for (i, hers) in [[true, false], [false, true]].into_iter().enumerate() {
            super::tell_aboard(&mut physics, vehicles, Some(i));
            assert_eq!(aboard(&physics), hers);
            super::tell_aboard(&mut physics, vehicles, None);
            assert_eq!(aboard(&physics), [false, false]);
            // Its AI's steering reaches the wheel whole: as that of a car
            // she never sat in.
            let mut fresh = Physics::new();
            let never = fresh.add_vehicle(&spec, Vec3::ZERO, 0.0);
            crate::traffic::drive_ai(&mut fresh, never, steer);
            let id = vehicles[i].id.unwrap();
            crate::traffic::drive_ai(&mut physics, id, steer);
            let wheels = |p: &Physics, id| -> Vec<f32> {
                p.vehicle_wheels(id).iter().map(|w| w.0).collect()
            };
            assert_eq!(wheels(&physics, id), wheels(&fresh, never));
        }
    }

    // `Vehicle.StartTankHijackMotion` (0x82348020): the steering at -0.2 is
    // to the right, and holds until its stop.
    #[test]
    fn a_tank_its_hijack_steers_turns_right_until_told_to_stop() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut world = m2_engine::World::by_hand(Default::default()).expect("a world");
        world.physics = crate::npc::tests::ground();
        let spec = crate::npc::tests::tank(Default::default());
        let ids = [10.0, 30.0].map(|x| {
            let id = (world.physics).add_vehicle(&spec, Vec3::new(x, 0.1, 0.0), 0.0);
            let v = crate::traffic::tests::parked(spec.clone(), id, x as u32);
            game.scene.vehicles.push(v);
            id
        });
        game.scene.world = Some(world);
        // How far each turned to the right in `seconds`, radians.
        let turned = |game: &mut Game, seconds: f32| {
            let facing = |game: &Game| {
                let physics = &game.scene.world.as_ref().unwrap().physics;
                ids.map(|id| {
                    let z = (physics.vehicle_transform(id).unwrap()).transform_vector3(Vec3::Z);
                    z.x.atan2(z.z)
                })
            };
            let before = facing(game);
            for _ in 0..(seconds / DT) as usize {
                game.step(Intent::default(), DT);
            }
            let after = facing(game);
            // Facing +z with y up, right is -x.
            [0, 1].map(|i| before[i] - after[i])
        };
        turned(&mut game, 1.0);
        game.hijack_steer = Some((ids[0], -0.2));
        let [steered, other] = turned(&mut game, 1.0);
        assert!(steered > 0.05, "turned {steered}");
        assert!(other.abs() < 0.01, "the other turned {other}");
        game.hijack_steer = None;
        turned(&mut game, 1.0);
        let [stopped, _] = turned(&mut game, 1.0);
        assert!(stopped.abs() < 0.01, "still turning {stopped}");
    }

    // One of a pursuit's own tanks, hijacked: the pursuit turned it left,
    // to her, over what its script asked for.
    #[test]
    fn a_pursuits_tank_its_hijack_steers_turns_right_too() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut world = m2_engine::World::by_hand(Default::default()).expect("a world");
        world.physics = crate::npc::tests::ground();
        let spec = crate::npc::tests::tank(Default::default());
        // Facing +z, she is to its left (+x).
        let at = Vec3::new(-30.0, 0.1, 0.0);
        let id = world.physics.add_vehicle(&spec, at, 0.0);
        let mut v = crate::traffic::tests::parked(spec, id, 0x77);
        v.spot = Some((0x77, at, 0.0));
        game.scene.vehicles.push(v);
        game.scene.world = Some(world);
        game.pursuers.commandeer(0x77, "Vza", "x".into(), at);
        let turned = |game: &mut Game| {
            let facing = |game: &Game| {
                let physics = &game.scene.world.as_ref().unwrap().physics;
                let z = (physics.vehicle_transform(id).unwrap()).transform_vector3(Vec3::Z);
                z.x.atan2(z.z)
            };
            let before = facing(game);
            for _ in 0..60 {
                game.step(Intent::default(), DT);
            }
            before - facing(game)
        };
        let chasing = turned(&mut game);
        assert!(chasing < -0.05, "the pursuit turned it {chasing}");
        game.hijack_steer = Some((id, -0.2));
        turned(&mut game);
        let steered = turned(&mut game);
        assert!(steered > 0.05, "turned {steered}");
        game.hijack_steer = None;
        turned(&mut game);
        let chasing = turned(&mut game);
        assert!(chasing < -0.05, "the pursuit's again, it turned {chasing}");
    }

    // Disguised as the VZ, she is not chased by a car of theirs a soldier
    // took; the disguise gone, she is again.
    #[test]
    fn a_soldiers_chase_stops_while_she_passes_for_his_faction() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut world = m2_engine::World::by_hand(Default::default()).expect("a world");
        world.physics = crate::npc::tests::ground();
        let spec = crate::npc::tests::tank(Default::default());
        // Facing +z, she is to its left (+x).
        let at = Vec3::new(-30.0, 0.1, 0.0);
        let id = world.physics.add_vehicle(&spec, at, 0.0);
        let mut v = crate::traffic::tests::parked(spec, id, 0x77);
        v.spot = Some((0x77, at, 0.0));
        game.scene.vehicles.push(v);
        game.scene.world = Some(world);
        game.pursuers.commandeer(0x77, "Vza", "x".into(), at);
        // How far it turns to her in a second, half a second after her
        // disguise changed.
        let turned = |game: &mut Game, disguise: Option<&'static str>| {
            game.scene.people.set_disguise(disguise);
            let facing = |game: &Game| {
                let physics = &game.scene.world.as_ref().unwrap().physics;
                let z = (physics.vehicle_transform(id).unwrap()).transform_vector3(Vec3::Z);
                z.x.atan2(z.z)
            };
            for _ in 0..30 {
                game.step(Intent::default(), DT);
            }
            assert_eq!(game.gunships.disguised_as, disguise);
            let before = facing(game);
            for _ in 0..30 {
                game.step(Intent::default(), DT);
            }
            facing(game) - before
        };
        let chasing = turned(&mut game, None);
        assert!(chasing > 0.02, "it turned {chasing}");
        let fooled = turned(&mut game, Some("Vza"));
        assert!(fooled.abs() < 0.01, "fooled, it turned {fooled}");
        let world = game.scene.world.as_ref().unwrap();
        let speed = world.physics.vehicle_velocity(id).length();
        assert!(speed < 0.5, "fooled, it still does {speed} m/s");
        let again = turned(&mut game, None);
        assert!(again > 0.02, "after, it turned {again}");
    }

    // A car an AI steers each tick turns its front wheels all the way over;
    // one nobody drives has its inputs cleared.
    #[test]
    fn an_ai_drivers_steering_builds_up_and_an_empty_cars_is_cleared() {
        let mut spec = crate::npc::tests::tank(Default::default());
        (spec.kind, spec.tracked) = ("car".to_owned(), false);
        for w in &mut spec.wheels {
            w.steers = w.centre.z > 0.0;
        }
        let mut physics = crate::npc::tests::ground();
        let id = physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let steer = m2_engine::VehicleControls {
            steer: 1.0,
            ..Default::default()
        };
        let turned = |p: &Physics| {
            let wheels = p.vehicle_wheels(id);
            wheels.iter().map(|w| w.0.abs()).fold(0.0, f32::max)
        };
        for _ in 0..90 {
            physics.step(1.0 / 60.0);
            assert!(!physics.driven_now(id));
            crate::traffic::drive_ai(&mut physics, id, steer);
            super::clear_undriven(&mut physics, &[id]);
        }
        // The AI handling's lock is 1 rad.
        assert!(turned(&physics) > 0.95, "turned {:.2}", turned(&physics));
        physics.step(1.0 / 60.0);
        super::clear_undriven(&mut physics, &[id]);
        assert!(turned(&physics) < 0.05, "turned {:.2}", turned(&physics));
    }

    /// The view from the origin along `ahead`.
    fn seen_along(ahead: Vec3) -> Option<m2_engine::Frustum> {
        let lens = Mat4::perspective_rh(1.0, 1.0, 0.1, 1000.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, ahead, Vec3::Y);
        Some(m2_engine::Frustum::from_view_proj(lens * view))
    }

    // The game's own step runs the 360's prune (0x82236D40): the pursuit
    // car's driver, waiting on foot, goes once unseen past 100 m; nearer,
    // or seen, he stays, and so do a boat's, another car's, and the units
    // still in play.
    #[test]
    fn the_games_step_prunes_a_pursuits_unseen_waiting_people() {
        use crate::pursuers::Kind;
        const TRAFFIC: u32 = 0x77;
        let first = crate::pursuers::FIRST_ENTITY;
        let all = [first, first + 1, first + 2, TRAFFIC];
        let left = |far: f32, ahead: Vec3| {
            let mut game = game_with_people_put_out(&all, Vec3::Z * far);
            for (kind, e) in [Kind::Car, Kind::Tank, Kind::Boat].into_iter().zip(all) {
                assert_eq!(sent(&mut game, kind), e);
            }
            assert_eq!(game.scene.people.npcs.len(), 4);
            // A soldier sent on foot or placed: in play, never waiting.
            let rig = crate::npc::tests::rig();
            let brain = crate::npc::Brain::Post { facing: 0.0 };
            let at = Vec3::Z * far;
            let man = crate::npc::Npc::new(0, &rig, at, 0.0, brain, Some(7));
            game.scene.people.npcs.push(man);
            game.scene.people.view = seen_along(ahead);
            for _ in 0..3 {
                game.step(Intent::default(), 1.0 / 60.0);
            }
            for kind in [Kind::Car, Kind::Tank, Kind::Boat] {
                assert_eq!(game.pursuers.out("Vza", kind), 1, "{kind:?} in play");
            }
            game.scene.people.npcs.len()
        };
        assert_eq!(left(150.0, Vec3::Z), 5, "seen, all stay");
        assert_eq!(left(90.0, Vec3::NEG_Z), 5, "unseen but near, all stay");
        assert_eq!(left(110.0, Vec3::NEG_Z), 3, "the car's and the tank's go");
    }

    // One who waits in sight goes when she looks away; one put out of a
    // car a soldier took to chase her was not sent, and stays.
    #[test]
    fn a_waiting_pursuer_goes_once_she_looks_away() {
        let first = crate::pursuers::FIRST_ENTITY;
        let mut game = game_with_people_put_out(&[first, 0x77], Vec3::Z * 120.0);
        sent(&mut game, crate::pursuers::Kind::Car);
        game.pursuers
            .commandeer(0x77, "Vza", "x".into(), Vec3::ZERO);
        game.scene.people.view = seen_along(Vec3::Z);
        game.step(Intent::default(), 1.0 / 60.0);
        assert_eq!(game.scene.people.npcs.len(), 2);
        game.scene.people.view = seen_along(Vec3::NEG_Z);
        game.step(Intent::default(), 1.0 / 60.0);
        assert_eq!(game.scene.people.npcs.len(), 1);
    }

    #[test]
    fn heavy_vehicles_borrow_the_lorrys_horn_others_the_cars() {
        assert!(super::heavy_horn("car", "Transport Truck", false));
        assert!(super::heavy_horn("car", "LAV III (Base)", false));
        assert!(super::heavy_horn("tank", "ZTZ98", true));
        assert!(!super::heavy_horn("car", "Valiant (4door)", false));
        assert!(!super::heavy_horn("boat", "RIB36", false));
        assert!(!super::has_driver(&[]));
    }

    use m2_engine::TemplateInfo;

    use super::*;

    // PirCon002's T300 with its 25 rum crates, as the check sees it: the
    // goods are loaded before (or after) she sits in, and she drives 300 m
    // at 15 m/s, 60 frames a second. The pass line prints at 100 and
    // 250 m; one crate off before 250 m gives the "k of 25" line.
    #[test]
    fn the_goods_aboard_line_prints_after_real_driving() {
        let label = |_: usize| "T300 (empty)".to_owned();
        let drive = |loaded_late: bool, drop_at: Option<f32>| {
            let mut state = None;
            let mut out = Vec::new();
            let step = 15.0 / 60.0;
            for f in 0..(300.0 / step) as usize + 2 {
                let x = f as f32 * step;
                let riding: Vec<(u32, usize, Vec3, bool)> = (0..25)
                    .map(|k| {
                        let on =
                            !(loaded_late && f < 30) && !(k == 0 && drop_at.is_some_and(|d| x > d));
                        (0x10f4b8 + k, 29, Vec3::ZERO, on)
                    })
                    .collect();
                let (next, lines) = cargo_drive_marks(
                    state,
                    Some(29),
                    Some(Vec3::new(x, 0.0, 0.0)),
                    &riding,
                    label,
                );
                state = next;
                out.extend(lines);
            }
            out
        };
        let lines = drive(false, None);
        assert_eq!(
            lines[..2],
            [
                "cargo: all 25 goods still aboard the T300 (empty) after 100 m of driving",
                "cargo: all 25 goods still aboard the T300 (empty) after 250 m of driving",
            ]
        );
        // Loaded half a second after she sat in: it arms then.
        assert!(
            drive(true, None)
                .iter()
                .any(|l| l.contains("all 25 goods still aboard the T300 (empty) after 250 m"))
        );
        // A crate off at 120 m.
        let lines = drive(false, Some(120.0));
        assert_eq!(
            lines[1],
            "cargo: 24 of 25 goods aboard the T300 (empty) after 250 m of driving"
        );
        // Not driving, or nothing aboard: nothing.
        let (s, l) = cargo_drive_marks(None, None, Some(Vec3::ZERO), &[], label);
        assert!(s.is_none() && l.is_empty());
        // A jump of a kilometre (a teleport) counts 50 m at most.
        let riding = [(1, 3, Vec3::ZERO, true)];
        let (s, _) = cargo_drive_marks(None, Some(3), Some(Vec3::ZERO), &riding, label);
        let (s, l) = cargo_drive_marks(s, Some(3), Some(Vec3::X * 1000.0), &riding, label);
        assert!(l.is_empty());
        assert_eq!(s.map(|s| s.2), Some(50.0));
    }

    /// Her on level ground among pickups of made-up templates with the
    /// records of the 360's: health, fuel, cash, rifle rounds, grenades,
    /// rockets, a soldier's own grenade, her own guns and one she has not.
    const SUPPLIES: [u32; 7] = [60, 61, 62, 63, 64, 65, 66];
    const HER_RIFLE: u32 = 40;
    const HER_LAUNCHER: u32 = 50;
    const OTHER_GUN: u32 = 70;

    fn game_with_pickup_records() -> Game {
        use crate::combat::{Rounds, tests::thrown_weapon};
        use m2_engine::pickup::{AMMUNITION, CASH, EQUIPMENT, FUEL, HEALTH, PickupInfo};
        let mut index = m2_engine::WorldIndex::default();
        for (id, kind, ammo) in [
            (60, HEALTH, None),
            (61, CASH, None),
            (62, FUEL, None),
            (63, AMMUNITION, Some(HER_RIFLE)),
            (64, AMMUNITION, Some(21)),
            (65, AMMUNITION, Some(HER_LAUNCHER)),
            (66, EQUIPMENT, Some(21)),
            (HER_RIFLE, EQUIPMENT, Some(HER_RIFLE)),
            (HER_LAUNCHER, EQUIPMENT, Some(HER_LAUNCHER)),
            (OTHER_GUN, EQUIPMENT, Some(71)),
        ] {
            let records: Vec<_> = ammo.map(|a| (a, 2)).into_iter().collect();
            let info = PickupInfo {
                kind,
                radius: 1.0,
                ammo,
                rounds: 2,
                gives: records.clone(),
                walked: records,
                heals: if kind == HEALTH { 50 } else { 0 },
                icon: None,
                effect: None,
            };
            index.template_db.leavings.pickups.insert(id, info);
        }
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut world = m2_engine::World::by_hand(index).expect("a world");
        world.physics = crate::npc::tests::ground();
        game.scene.world = Some(world);
        game.on_foot = true;
        game.scene.player.as_mut().unwrap().landed = true;
        let c = &mut game.combat;
        c.set_thrown(thrown_weapon(20, "Grenade", 9, 1), None, None);
        c.carbine_only();
        c.rifle.template = Some(HER_RIFLE);
        c.launcher.template = Some(HER_LAUNCHER);
        c.second = Some(Weapon::Rpg);
        c.launcher_rounds = Some(Rounds::default());
        game
    }

    fn lay(game: &mut Game, template: u32, at: Vec3) {
        let weapon = match template {
            HER_RIFLE | OTHER_GUN => Some(Weapon::Rifle),
            HER_LAUNCHER => Some(Weapon::Rpg),
            _ => None,
        };
        let what = crate::flights::Leaves {
            template,
            reach: 1.0,
            weapon,
            health: if template == 60 { 50.0 } else { 0.0 },
            cash: if template == 61 { 1000 } else { 0 },
            fuel: if template == 62 { 25 } else { 0 },
            ..Default::default()
        };
        game.scene.flights.leave(crate::flights::Pickup {
            from: 0x100 + template,
            what,
            at,
            yaw: 0.0,
        });
    }

    fn lying(game: &Game) -> Vec<u32> {
        let all = game.scene.flights.pickups().iter();
        all.map(|p| p.what.template).collect()
    }

    /// Walks her from 2 m short of the origin to it, no key pressed.
    fn walk_to_the_origin(game: &mut Game) {
        let p = game.scene.player.as_mut().unwrap();
        p.character.position = Vec3::new(0.0, 0.0, -2.0);
        p.yaw = 0.0;
        for _ in 0..300 {
            let z = (game.scene.player.as_ref().unwrap().character.position).z;
            let forward = Intent {
                movement: if z < -0.6 { Vec2::Y } else { Vec2::ZERO },
                walk: true,
                ..Intent::default()
            };
            game.step(forward, 1.0 / 60.0);
        }
        let at = game.scene.player.as_ref().unwrap().character.position;
        assert!(at.length() < 0.9, "she got to {at}");
    }

    fn fill(game: &mut Game, full: bool) {
        let c = &mut game.combat;
        c.hp = if full { c.max_hp } else { 10.0 };
        c.rifle_rounds.stored = if full { c.rifle.spare } else { 0 };
        let spare = c.launcher.spare;
        c.launcher_rounds.as_mut().unwrap().stored = if full { spare } else { 0 };
        c.grenades = if full { 9 } else { 0 };
    }

    /// Playtest 2026-12-29 (67, 72): each kind of ammunition and supply goes
    /// as she walks over it, no key pressed, also with her full, as the 360
    /// has it (0x8228F5E8); the soldier's own grenade (66) by Brendan's
    /// decision.
    #[test]
    fn ammunition_and_supplies_are_taken_walking_over_them_full_or_not() {
        for full in [false, true] {
            for template in SUPPLIES {
                let mut game = game_with_pickup_records();
                fill(&mut game, full);
                lay(&mut game, template, Vec3::ZERO);
                walk_to_the_origin(&mut game);
                assert_eq!(lying(&game), [], "{template}, full {full}");
                let c = &game.combat;
                let had = match template {
                    60 => c.hp > 10.0,
                    61 => game.earned == [(1000, 0)],
                    62 => game.earned == [(0, 25)],
                    63 => c.rifle_rounds.stored > 0,
                    65 => c.launcher_rounds.unwrap().stored > 0,
                    _ => c.grenades > 0,
                };
                assert!(had, "{template}, full {full}");
            }
        }
    }

    /// Rockets she has no launcher for stay lying (0x8228F5E8: a match among
    /// her weapons), and the use key is not theirs.
    #[test]
    fn rockets_with_no_launcher_stay_and_take_no_key() {
        let mut game = game_with_pickup_records();
        game.combat.second = None;
        lay(&mut game, 65, Vec3::ZERO);
        walk_to_the_origin(&mut game);
        assert_eq!(lying(&game), [65]);
        assert_eq!(game.hud_info(None).prompt, None);
        // A car behind her as she looks at them: the key gets her in.
        let spec = crate::npc::tests::tank(Default::default());
        let world = game.scene.world.as_mut().unwrap();
        let id = world
            .physics
            .add_vehicle(&spec, Vec3::new(0.0, 0.1, -5.0), 0.0);
        let car = crate::traffic::tests::parked(spec, id, 0x77);
        game.scene.vehicles.push(car);
        let press = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        game.step(press, 1.0 / 60.0);
        let driving = game.scene.player.as_ref().unwrap().driving;
        assert!(driving.is_some() || game.boarding.is_some(), "no way in");
    }

    /// A gun stays with its prompt as she walks over it, one she carries
    /// also with her full (0x82432F68 asks for no room), until the key.
    #[test]
    fn a_gun_keeps_its_prompt_and_the_key() {
        for (template, worded) in [(HER_RIFLE, "Take Ammo"), (OTHER_GUN, "Equip")] {
            for full in [false, true] {
                let mut game = game_with_pickup_records();
                fill(&mut game, full);
                lay(&mut game, template, Vec3::ZERO);
                walk_to_the_origin(&mut game);
                assert_eq!(lying(&game), [template]);
                let prompt = game.hud_info(None).prompt.unwrap_or_default();
                assert!(prompt.starts_with(worded), "{prompt:?}, full {full}");
                let press = Intent {
                    use_pressed: true,
                    ..Intent::default()
                };
                game.step(press, 1.0 / 60.0);
                assert!(!lying(&game).contains(&template), "{worded}, full {full}");
            }
        }
    }

    /// A dead soldier's rifle comes down before the health he leaves: the
    /// health is taken all the same, and the rifle then offered (0x82432F68).
    #[test]
    fn health_under_a_dead_soldiers_gun_is_taken() {
        let mut game = game_with_pickup_records();
        fill(&mut game, false);
        lay(&mut game, OTHER_GUN, Vec3::ZERO);
        lay(&mut game, 60, Vec3::ZERO);
        walk_to_the_origin(&mut game);
        assert_eq!(lying(&game), [OTHER_GUN]);
        let prompt = game.hud_info(None).prompt.unwrap_or_default();
        assert!(prompt.starts_with("Equip"), "{prompt:?}");
    }

    // The 360's pickup rule by `Type` (0x8228F5E8): a pickup with no
    // ammunition record (a munitions laptop, `Type` 0 with 1 health) is
    // taken though she is whole and none of her weapons fires what it
    // names; one with ammunition records she has no weapon for is not.
    #[test]
    fn a_pickup_with_no_ammunition_record_is_always_taken() {
        use m2_engine::pickup::{AMMUNITION, HEALTH, PickupInfo};
        let mut templates = m2_engine::Templates::default();
        let info = |kind, walked: Vec<(u32, u32)>| PickupInfo {
            kind,
            radius: 1.0,
            ammo: Some(0x8000_844c),
            rounds: 1,
            gives: vec![(0x8000_844c, 1)],
            walked,
            heals: 1,
            icon: None,
            effect: None,
        };
        templates.leavings.pickups.insert(1, info(HEALTH, vec![]));
        templates
            .leavings
            .pickups
            .insert(2, info(AMMUNITION, vec![(0x8000_844c, 1)]));
        let laptop = crate::flights::Leaves {
            template: 1,
            health: 1.0,
            ..Default::default()
        };
        let coilgun_ammo = crate::flights::Leaves {
            template: 2,
            ..Default::default()
        };
        let none = crate::combat::Refill::default();
        assert!(usable_pickup(&templates, &laptop, none));
        assert!(!usable_pickup(&templates, &coilgun_ammo, none));
        // Ammunition a weapon of hers takes is taken whether or not she has
        // room for it (0x8228F5E8 -> 0x82285C98: no room test).
        let full = crate::combat::Refill {
            rifle: 30,
            ..Default::default()
        };
        assert!(usable_pickup(&templates, &coilgun_ammo, full));
    }

    // Playtest 2026-12-24, on the roof in OilCon002, with synthetic data
    // of the shapes its log shows: the C4 crate (a grenade record of 0 and
    // a C4 one of 1) goes to the C4 she carries none of; the grenades to
    // hers at 0; the rockets stay with no launcher.
    #[test]
    fn a_c4_crate_is_taken_with_no_c4_left_and_rockets_are_not() {
        use crate::combat::{Refill, tests::thrown_weapon};
        use m2_engine::pickup::{AMMUNITION, PickupInfo};
        let (grenade, c4, rocket) = (21, 31, 51);
        let (one_c4, box_of, rockets) = (1, 2, 3);
        let mut templates = m2_engine::Templates::default();
        for (id, gives) in [
            (one_c4, vec![(grenade, 0), (c4, 1)]),
            (box_of, vec![(grenade, 20), (c4, 0)]),
            (rockets, vec![(rocket, 20)]),
        ] {
            templates.leavings.pickups.insert(
                id,
                PickupInfo {
                    kind: AMMUNITION,
                    radius: 1.0,
                    ammo: Some(gives[0].0),
                    rounds: gives[0].1,
                    walked: gives.clone(),
                    gives,
                    heals: 0,
                    icon: None,
                    effect: None,
                },
            );
        }
        let mut combat = Combat::default();
        combat.set_thrown(
            thrown_weapon(20, "Grenade", 9, 1),
            Some(thrown_weapon(30, "C4", 5, 2)),
            None,
        );
        // The scripts' loadout: both, with nothing in reserve.
        combat.carbine_only();
        combat.carry_thrown(["Carbine", "Grenade", "C4"]);
        let mut flights = crate::flights::Flights::default();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let lying = |template| crate::flights::Leaves {
            template,
            ..Default::default()
        };
        let mut take = |combat: &mut Combat, template| {
            let what = lying(template);
            let refill = crate::mission::refill(&templates, combat, &what);
            let usable = usable_pickup(&templates, &what, refill);
            if usable {
                let p = crate::flights::Pickup {
                    from: 0,
                    what,
                    at: Vec3::ZERO,
                    yaw: 0.0,
                };
                take_up(combat, &mut flights, &templates, &mut player, p, true);
            }
            usable
        };
        assert!(take(&mut combat, one_c4));
        assert_eq!((combat.grenades, combat.charges), (0, 1));
        assert!(take(&mut combat, box_of));
        assert_eq!((combat.grenades, combat.charges), (9, 1));
        // To her most and no further; full, it is still taken (no room
        // test in 0x82285C98).
        for _ in 0..5 {
            assert!(take(&mut combat, one_c4));
        }
        assert_eq!(combat.charges, 5);
        assert!(!take(&mut combat, rockets));
        // An empty loadout (a loaded save's) leaves her the C4 too; one
        // that names other weapons does not, and the crate stays.
        combat.carbine_only();
        combat.carry_thrown([]);
        assert!(take(&mut combat, one_c4));
        combat.carbine_only();
        combat.carry_thrown(["Carbine", "Grenade"]);
        assert!(!take(&mut combat, one_c4));
        assert_eq!(combat.charges, 0);
        let refill = crate::mission::refill(&templates, &combat, &lying(one_c4));
        assert_eq!(refill, Refill::default());
        // The log says the grenade record gives none, not that she is full.
        let why = crate::mission::refusal(&templates, &combat, &lying(one_c4));
        assert!(why.contains("0x15 record gives none"), "{why}");
        assert!(!why.contains("to her Grenade"), "{why}");
        assert!(
            why.contains("1 of 2 records for no weapon of hers"),
            "{why}"
        );
    }

    #[test]
    fn the_sink_check_finds_water_deeper_than_a_car() {
        // The sea at -36; the sea floor falls away east of x 100 (-40 to
        // x 200, -60 from it): 6 m deep is first met at x 200.
        let water = |_: f32, _: f32| Some(-36.0);
        let ground = |x: f32, _: f32| {
            Some(if x < 100.0 {
                -30.0
            } else if x < 200.0 {
                -40.0
            } else {
                -60.0
            })
        };
        let at = deep_spot(Vec3::ZERO, ground, water, 6.0).unwrap();
        assert!(at.x >= 200.0 && at.y == -36.0, "{at}");
        // Shallow everywhere, or dry: none.
        assert!(deep_spot(Vec3::ZERO, |_, _| Some(-38.0), water, 6.0).is_none());
        assert!(deep_spot(Vec3::ZERO, ground, |_, _| None, 6.0).is_none());
    }

    #[test]
    fn she_is_heard_struck_by_her_hero_templates_sound_key() {
        let mut db = m2_engine::Templates::default();
        db.names.insert(3, "mattias".into());
        db.sound_keys.insert(3, 0x68ec_ad2a);
        assert_eq!(her_sound_key(&db, "Mattias"), 0x68ec_ad2a);
        assert_eq!(her_sound_key(&db, "Jennifer"), 0);
    }

    /// The nuke's blast went off by its template's id and its script's
    /// light was never set.
    #[test]
    fn a_blast_and_what_it_links_to_are_spawned_for_their_lights() {
        let mut db = m2_engine::Templates::default();
        let link = |child| m2_engine::lights::Link {
            turn: m2_math::glam::Quat::IDENTITY,
            child,
            offset: Vec3::ZERO,
        };
        db.links.insert(7, vec![link(8)]);
        let fx = |template, hold| combat::GameFx {
            template,
            at: Vec3::ZERO,
            hold,
            turn: None,
            owner: None,
            surface: None,
        };
        let asked = [
            fx(combat::FxTemplate::Id(7), None),
            fx(combat::FxTemplate::Id(9), Some(1)),
            fx(combat::FxTemplate::Name("x".into()), None),
        ];
        assert_eq!(spawned(&asked, &db), [7, 8]);
    }

    #[test]
    fn a_round_is_heard_by_its_own_sound_key_else_its_ammunitions() {
        let mut db = m2_engine::Templates::default();
        // A round with a key of its own; a gun whose ammunition has one.
        db.sound_keys.insert(7, 0x69db_8e2c);
        db.leavings.ammo.insert(9, 7);
        assert_eq!(round_sound_key(&db, 7), 0x69db_8e2c);
        assert_eq!(round_sound_key(&db, 9), 0x69db_8e2c);
        assert_eq!(round_sound_key(&db, 5), 0);
    }

    #[test]
    fn a_vehicles_sound_key_is_found_by_label_else_by_model() {
        let mut db = m2_engine::Templates::default();
        db.names.insert(5, "veh_jeep".into());
        db.sound_keys.insert(5, 0xa1);
        db.infos.insert(
            9,
            m2_engine::TemplateInfo {
                model: Some(0x77),
                vehicle: Some(m2_engine::VehicleKind::Car),
                engine: None,
                person: false,
                human: false,
            },
        );
        db.sound_keys.insert(9, 0xb2);
        assert_eq!(vehicle_sound_key(&db, "veh_jeep", 0x77), Some(0xa1));
        assert_eq!(vehicle_sound_key(&db, "RTR (crappy)", 0x77), Some(0xb2));
        assert_eq!(vehicle_sound_key(&db, "RTR (crappy)", 0x78), None);
    }

    #[test]
    fn the_scripts_screen_stays_till_they_take_it_down() {
        let mut backend = m2_render::NullBackend::new();
        let scene = Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.arrival = Some(0.0);
        // Through the fades before the move, with nothing loading.
        game.arrive(5.0);
        assert!(game.arrival.is_some());
        // However long: no limit of the port's own.
        game.arrive(SCREEN_STUCK);
        assert!(game.arrival.is_some());
    }

    #[test]
    fn only_a_car_she_takes_herself_earns_her_car_remark() {
        use m2_engine::world::VehicleKind as K;
        assert!(car_remark(Some(K::Car), false));
        // Seated in the start's speedboat by the scripts (playtest 8).
        assert!(!car_remark(Some(K::Boat), true));
        assert!(!car_remark(Some(K::Car), true));
        for kind in [K::Boat, K::Tank, K::Helicopter, K::Unknown] {
            assert!(!car_remark(Some(kind), false), "{kind:?}");
        }
        assert!(!car_remark(None, false));
    }

    // 0x8229F440: her `Hijack` line comes of a rider pulled out, not of
    // getting in (playtest of 2026-12-29, 46: "POLICE!" on getting back on
    // her own bike).
    #[test]
    fn an_empty_car_earns_no_car_remark() {
        let mut game = game_with_people_put_out(&[], Vec3::ZERO);
        let mut index = m2_engine::WorldIndex::default();
        let info = m2_engine::world::TemplateInfo {
            model: None,
            vehicle: Some(m2_engine::world::VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        let car = crate::hijack::tests::truck(0x50, &[("seat_driver", "Civ Driver")]);
        let label = m2_engine::world::member_stem(&car.spec.label).to_ascii_lowercase();
        index.template_db.by_name.insert(label, info);
        game.scene.vehicles = vec![car];
        game.scene.world = Some(World::by_hand(index).unwrap());
        let get_in = |game: &mut Game| {
            game.scene.player.as_mut().unwrap().driving = Some(0);
            game.take_from_driver(0);
            game.car_remark_due()
        };
        assert!(get_in(&mut game), "its driver pulled out");
        // Off it and back on: nobody is there any more.
        assert!(!get_in(&mut game), "empty");
        // An action hijack: only the one thrown out speaks.
        game.robbed = Some(0);
        game.foes_get_out(0);
        assert!(!game.car_remark_due(), "an action hijack");
    }

    // The same by the use key, as in play: the rider is asked after before
    // the seat is emptied. Off the car and on again, nobody is there; with
    // no door in the way (a motorbike) only the rider speaks.
    #[test]
    fn the_use_key_earns_her_car_remark_only_through_a_door_with_a_rider() {
        use m2_engine::CollisionShape;
        use m2_engine::seats::{Entrance, EntranceParams, EntranceToSeatRow, Seat, VehicleSeats};
        use m2_engine::world::{TemplateInfo, VehicleKind};
        let (seat, way, door) = (m2_assets::name_hash("seat_driver"), 5, 7);
        for has_door in [true, false] {
            let mut index = m2_engine::WorldIndex::default();
            let info = TemplateInfo {
                model: None,
                vehicle: Some(VehicleKind::Car),
                engine: None,
                person: false,
                human: false,
            };
            index.template_db.by_name.insert("test".into(), info);
            let mut world = World::by_hand(index).unwrap();
            let ground = CollisionShape::cuboid(Vec3::new(100.0, 5.0, 100.0));
            let below = Vec3::Y * -5.0;
            (world.physics).add_static(StaticKey::Cell(1), &ground, below, Quat::IDENTITY);
            let mut car = crate::hijack::tests::truck(0x50, &[("seat_driver", "Civ Driver")]);
            assert_eq!(car.spec.label, "test");
            let entrance = Entrance {
                name: way,
                hardpoint: None,
                params: EntranceParams {
                    door: has_door.then_some(door),
                    ..EntranceParams::default()
                },
            };
            let at_door = Vec3::new(-2.0, 0.5, 0.0);
            car.spec.entrances = vec![(entrance, at_door)];
            car.spec.seating = Some(std::sync::Arc::new(VehicleSeats {
                seats: vec![Seat {
                    name: seat,
                    hardpoint: None,
                    driver: true,
                    gunner: false,
                    hijackable: true,
                    player_use: true,
                    toss_speed: -1.0,
                    min_ditch_speed: 5.0,
                    rows: vec![EntranceToSeatRow {
                        link_name: way,
                        can_enter: true,
                        can_exit: true,
                    }],
                    links: Vec::new(),
                    turret: None,
                    flags: Default::default(),
                    die_action: Default::default(),
                    camera: None,
                }],
                entrances: vec![entrance],
                turrets: Vec::new(),
                couplings: Vec::new(),
                doors: vec![m2_engine::vehicle_door::Door {
                    name: door,
                    kind: 0,
                    bone: 1,
                    axis: Vec3::Y,
                    open_angle: 1.0,
                    time_to_open: 0.3,
                    time_to_close: 0.3,
                    start_open: false,
                }],
            }));
            car.id = Some((world.physics).add_vehicle(&car.spec, Vec3::Y * 0.1, 0.0));
            let mut game = game_with_people_put_out(&[], Vec3::ZERO);
            game.scene.vehicles = vec![car];
            game.scene.world = Some(world);
            game.on_foot = true;
            let use_key = |game: &mut Game| {
                let asked = Intent {
                    use_pressed: true,
                    ..Intent::default()
                };
                game.step(asked, 1.0 / 60.0);
            };
            let driving = |game: &Game| game.scene.player.as_ref().unwrap().driving;
            let get_in = |game: &mut Game| {
                let her = game.scene.player.as_mut().unwrap();
                her.character.position = Vec3::new(-2.3, 0.1, 0.0);
                use_key(game);
                assert_eq!(driving(game), Some(0), "she is in");
                assert!(game.scene.vehicles[0].crew.is_empty());
                game.car_remark_due()
            };
            assert_eq!(get_in(&mut game), has_door, "from its driver");
            for _ in 0..600 {
                if driving(&game).is_none() {
                    break;
                }
                if game.boarding.is_some() {
                    game.step(Intent::default(), 1.0 / 60.0);
                } else {
                    use_key(&mut game);
                }
            }
            assert_eq!(driving(&game), None, "she is out");
            assert!(!get_in(&mut game), "empty");
        }
    }

    // 0x822882C0: `Destroy` is said by who did it, and only a hostile
    // vehicle has a line in any hero's table (44).
    #[test]
    fn a_step_remarks_only_on_a_foes_vehicle_she_wrecked() {
        use crate::combat::Remark;
        use m2_engine::chatter_lines::TargetWord;
        let said = |by_her: bool, relation: f32| {
            let mut game = game_with_people_put_out(&[], Vec3::ZERO);
            game.scene.player.as_mut().unwrap().landed = true;
            let relations = [(("Oil", crate::npc::PMC), relation)];
            // The templates' own, which the step would else read anew.
            let authored = [("VZ".to_owned(), "OC".to_owned(), -100.0)];
            game.scene.people.set_authored_relations(&authored);
            (game.scene.people).set_relations(relations.into_iter().collect());
            let mut world = World::by_hand(m2_engine::WorldIndex::default()).unwrap();
            let mut v = crate::hijack::tests::truck(0x50, &[("seat_driver", "OC Soldier")]);
            v.id = Some((world.physics).add_vehicle(&v.spec, Vec3::new(40.0, 0.1, 0.0), 0.0));
            v.wrecked = true;
            game.scene.vehicles = vec![v];
            game.scene.world = Some(world);
            game.on_foot = true;
            game.combat.wrecked_now.push((0, by_her));
            game.step(Intent::default(), 1.0 / 60.0);
            assert!(game.combat.wrecked_now.is_empty());
            // Whose it was is asked before its crew are put out of it to die
            // (0x822A5D98), which happens in the same step.
            assert!(game.scene.vehicles[0].crew.is_empty());
            game.combat.take_remarks()
        };
        assert_eq!(said(false, -100.0), [], "another's");
        assert_eq!(said(true, 0.0), [Remark::Wreck], "no foe's");
        let foes = said(true, -10.0);
        let [Remark::Kill(words)] = &foes[..] else {
            panic!("{foes:?}");
        };
        for w in [TargetWord::Vehicle, TargetWord::Enemy] {
            assert!(words.contains(&w.hash()), "{w:?}");
        }
    }

    #[test]
    fn the_use_prompt_names_vehicles_as_the_game_shows_them() {
        let info = |model| TemplateInfo {
            model: Some(model),
            vehicle: None,
            engine: None,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([
                ("m151 softtop (v2)".to_owned(), info(7)),
                ("amx30".to_owned(), info(9)),
            ]),
            names: HashMap::from([
                (0x8000_0001, "M151 Softtop (V2)".to_owned()),
                (0x8000_0002, "AMX30".to_owned()),
            ]),
            ..Templates::default()
        };
        // A template's label, whatever its case.
        assert_eq!(vehicle_name(&db, None, "amx30", 9), "AMX30");
        // A texture's (the play test's `vz_veh_truck_M151`): the template
        // that shares its model.
        assert_eq!(
            vehicle_name(&db, None, "vz_veh_truck_M151", 7),
            "M151 Softtop (V2)"
        );
        // Neither: as it is.
        assert_eq!(vehicle_name(&db, None, "vz_veh_boat", 3), "vz_veh_boat");
        // With the strings read, the name the game shows: its template's
        // `LocalizedName` string.
        let mut db = db;
        db.localized.insert(0x8000_0001, 0x1177_c0fc);
        let mut strings = m2_assets::StringTable::default();
        strings.strings.insert(0x1177_c0fc, "Jeep".to_owned());
        assert_eq!(
            vehicle_name(&db, Some(&strings), "vz_veh_truck_M151", 7),
            "Jeep"
        );
        // A key the strings lack: the template's name.
        strings.strings.clear();
        assert_eq!(
            vehicle_name(&db, Some(&strings), "vz_veh_truck_M151", 7),
            "M151 Softtop (V2)"
        );
    }

    // Each blast wears the world of its own `DamageKey` column (#720): a
    // bunker buster's stage as itself; the RPG's (named), one not known
    // and one with no `Explosive` as an RPG's; the satellite bomb's not
    // here.
    #[test]
    fn a_blast_wears_the_world_of_its_own_column() {
        let mut db = Templates::default();
        let e = |radius, damage, kind| Explosion {
            radius,
            damage,
            least: 0.0,
            force: 500.0,
            kind,
        };
        let buster = m2_assets::name_hash("BunkerBuster");
        for (id, name, ex) in [
            (
                1,
                "Explosion (Bunker Buster Stage 2)",
                Some(e(8.0, 4095.0, buster)),
            ),
            (
                2,
                "Explosion (Handheld RPG)",
                Some(e(5.0, 200.0, 0x1693_0afe)),
            ),
            (
                3,
                "Explosion (Handheld RPG Frag)",
                Some(e(15.0, 300.0, 0x74fd_1ba9)),
            ),
            (4, "Explosion (Smart Bomb)", None),
        ] {
            db.names.insert(id, name.to_owned());
            if let Some(ex) = ex {
                db.explosions.insert(id, ex);
            }
        }
        let at = Vec3::new(1.0, 2.0, 3.0);
        let own = went_off_blasts(&db, at, Some(combat::Blasted::Id(1))).unwrap();
        // The game check's pass line prints for it, and not for an RPG's.
        assert_eq!(
            own_column_line(&db, Some(combat::Blasted::Id(1)), &own).as_deref(),
            Some(
                "blast: Explosion (Bunker Buster Stage 2) wears the world as itself \
                 (column a4d5c1b6, 4095 over 8 m)"
            )
            .map(|l| l.replace("a4d5c1b6", &format!("{buster:08x}")))
            .as_deref()
        );
        let rpg_of = Some(combat::Blasted::Id(2));
        assert_eq!(
            own_column_line(&db, rpg_of, &went_off_blasts(&db, at, rpg_of).unwrap()),
            None
        );
        assert_eq!(own.len(), 1);
        assert_eq!(
            (own[0].kind, own[0].damage, own[0].radius),
            (buster, 4095.0, 8.0)
        );
        assert_eq!(own[0].at, at);
        let rpg = rocket_blasts(&db, at);
        assert_eq!(rpg.len(), 2, "the RPG's blast and its frag");
        let kinds = |b: &[Blast]| b.iter().map(|b| b.kind).collect::<Vec<_>>();
        for of in [
            Some(combat::Blasted::Id(2)),
            Some(combat::Blasted::Id(4)),
            Some(combat::Blasted::Named("Explosion (Handheld RPG)")),
            Some(combat::Blasted::Named(combat::fx::FINAL)),
            None,
        ] {
            let b = went_off_blasts(&db, at, of).unwrap();
            assert_eq!(kinds(&b), kinds(&rpg), "{of:?}");
        }
        assert!(went_off_blasts(&db, at, Some(combat::Blasted::Named(combat::fx::BOMB))).is_none());
    }

    // The satellite bomb: its explosion (150 to a `Building` row, which
    // takes 1.5 of `ExplosionLarge`) and, 2 s on, its final strike (750 at
    // the heart), so a tower of 4000 health falls to the fifth.
    #[test]
    fn a_strikes_bomb_wears_what_it_hits_and_strikes_again() {
        let mut db = Templates::default();
        let large = m2_assets::name_hash("ExplosionLarge");
        let e = |radius, damage, least, kind| Explosion {
            radius,
            damage,
            least,
            force: 300.0,
            kind,
        };
        let (bomb, frag, last) = (1, 2, 3);
        db.explosions.insert(bomb, e(20.0, 100.0, 100.0, large));
        db.explosions.insert(
            frag,
            e(50.0, 300.0, 40.0, m2_assets::name_hash("BulletLarge")),
        );
        db.explosions.insert(last, e(2.0, 500.0, 150.0, large));
        db.ordnance.timers.insert(
            bomb,
            m2_engine::ordnance::TimerInfo {
                seconds: 2.0,
                spawns: Some(last),
                removes: false,
            },
        );
        let at = Vec3::new(-1033.3, 109.2, 977.0);
        let (wears, later) = strike_blasts(&db, &[bomb, frag], at);
        assert_eq!(wears.len(), 2);
        assert!(wears.iter().all(|b| b.at == at));
        let [(after, strike)] = later[..] else {
            panic!("{} later", later.len())
        };
        assert_eq!((after, strike.template), (2.0, last));
        let building = |kind| if kind == large { 1.5 } else { 0.0 };
        let hit: f32 = wears
            .iter()
            .map(|b| b.at_distance(0.0) * building(b.kind))
            .sum::<f32>()
            + strike.damage_at(0.0) * building(strike.key.unwrap());
        assert_eq!(hit, 900.0);
        assert_eq!((4000.0 / hit).ceil(), 5.0);
    }

    /// Playtest 2026-12-29, 59: a street lamp a vehicle ran over was
    /// silent. The lamp is gone from the statics as it is knocked loose, so
    /// the meeting is handed on; its cue is the sound table's cell for the
    /// two keys, at the level of the closing speed (0x8235E3A8, 0x8235E798).
    #[test]
    fn a_lamp_knocked_loose_is_heard() {
        const LAMP: u32 = 0x8000_4d12;
        let mut index = m2_engine::WorldIndex::default();
        index.objects.push(m2_engine::world::ObjectPlacement {
            entity: 1,
            model: 7,
            position: Vec3::new(0.0, 0.0, 4.0),
            rotation: m2_math::glam::Quat::IDENTITY,
            named: false,
            fade: None,
            template: LAMP,
        });
        let db = &mut index.template_db;
        db.sound_keys.insert(LAMP, 2);
        // Rows (first the one keys unknown find), one column, cells of two
        // words.
        let mut d = vec![0u8; 0x48];
        for w in [1u32, 1, 1, 2, 0xc0e, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        db.sound_table = m2_engine::tuning::KeyTable::parse(&d);
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let block =
            m2_engine::LoosePiece::block(None, Vec3::Y * 3.0, Vec3::new(0.2, 3.0, 0.2), 90.0);
        world.loose_by_hand(7, m2_engine::Loose::single(block));
        let spec = crate::npc::tests::tank(Default::default());
        let id = world.physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let vehicles = [crate::traffic::tests::parked(spec, id, 2)];
        let crasher = Crasher {
            place: Mat4::IDENTITY,
            bounds: vehicles[0].spec.bounds,
            velocity: Vec3::Z * 15.0,
            mass: vehicles[0].spec.mass,
            sound: 1,
        };
        let key = StaticKey::Object(0);
        let at = Vec3::new(0.0, 1.0, 3.0);
        let touch = |closing| crate::destruct::Touch {
            key,
            at: Some(at),
            closing,
        };
        let mut met = Vec::new();
        run_into(
            &mut world,
            &mut Props::default(),
            &mut Destruction::default(),
            None,
            &crasher,
            vec![touch(2.0), touch(15.0)],
            (15.0, "test", None),
            |key, at, closing, mass| {
                met.push(combat::LooseMet {
                    vehicle: 0,
                    key,
                    at,
                    closing,
                    mass,
                });
            },
        );
        assert_eq!(met.len(), 1);
        assert_eq!((met[0].at, met[0].closing, met[0].mass), (at, 15.0, 90.0));
        let mut combat = Combat::default();
        combat.met_loose(&vehicles, |_| None, met.clone());
        let contacts = std::mem::take(&mut combat.contacts);
        let heard = contact_cues(
            &world.index,
            &world.physics,
            &Props::default(),
            &vehicles,
            contacts,
        );
        assert_eq!(heard.len(), 1);
        assert_eq!((heard[0].0, heard[0].1, heard[0].2), (at, 0xc0e, 0.75));
        // One it leaned on already was heard as it met it.
        combat.bumping_statics.insert((id, key));
        combat.met_loose(&vehicles, |_| None, met);
        assert!(combat.contacts.is_empty());
    }

    /// A strike's blast and its frag each hurt a tank by its row's cell
    /// for that explosion's own `DamageKey` (0x82291440, 0x82291640), not
    /// all as an `Explosion` and a `BulletLarge`: a `MediumArmor` takes 1
    /// of `ExplosionLarge`, 0.06 of `Explosion` and nothing of
    /// `BulletLarge`.
    #[test]
    fn a_strikes_blasts_hurt_a_tank_by_their_own_keys() {
        use m2_assets::name_hash as key;
        use m2_engine::ordnance::BlastInfo;
        let (bomb, frag) = (0x8000_0001, 0x8000_0002);
        let taken = |bomb_kind: &str, frag_kind: &str| {
            let mut backend = m2_render::NullBackend::new();
            let scene = Scene::new(&mut backend).unwrap();
            let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
            game.scene.player = Some(crate::player::Player::new(500.0, 0.0, 0.0, None));
            game.combat.damage_table = Some(m2_engine::tuning::DamageTable::from_cells(
                vec![key("MediumArmor")],
                vec![key("Explosion"), key("ExplosionLarge"), key("BulletLarge")],
                vec![0.06, 1.0, 0.0],
            ));
            let mut index = m2_engine::WorldIndex::default();
            let db = &mut index.template_db;
            db.names.insert(bomb, "Bomb".to_owned());
            for (id, kind, links) in [(bomb, bomb_kind, vec![frag]), (frag, frag_kind, vec![])] {
                let e = Explosion {
                    radius: 20.0,
                    damage: 100.0,
                    least: 100.0,
                    force: 0.0,
                    kind: key(kind),
                };
                db.explosions.insert(id, e);
                let info = BlastInfo {
                    radius: e.radius,
                    damage: e.damage,
                    min_damage: e.least,
                    links,
                    ..BlastInfo::default()
                };
                db.ordnance.blasts.insert(id, info);
            }
            let mut world = m2_engine::World::by_hand(index).unwrap();
            let spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning {
                health: Some(1000.0),
                key: Some(key("MediumArmor")),
                ..Default::default()
            });
            let id = (world.physics).add_vehicle(&spec, Vec3::new(8.0, 0.1, 0.0), 0.0);
            world.physics.step(1.0 / 60.0);
            (game.scene.vehicles).push(crate::traffic::tests::parked(spec, id, 2));
            game.scene.strikes.start(
                &m2_game::api::Command::Ordnance {
                    guid: 9,
                    what: "Bomb".into(),
                    at: [0.0, 2.0, 0.0],
                    launch: m2_game::airstrike::Launch::Velocity([0.0, -1.0, 0.0]),
                    fuse: m2_game::airstrike::Fuse::Distance(0.01),
                    target: None,
                    owner: None,
                },
                &world.index.template_db,
            );
            game.scene.world = Some(world);
            game.strike_impacts(0.1);
            assert_eq!(game.scene.strikes.went_off, 1);
            game.scene.vehicles[0].damage
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a}, not {b}");
        near(taken("ExplosionLarge", "BulletLarge"), 100.0);
        near(taken("Explosion", "ExplosionLarge"), 106.0);
        near(taken("BulletLarge", "Explosion"), 6.0);
    }

    // ChiCon001's apartment block (2000 health, a 64 m long box): a bunker
    // buster that hit its end, 32 m from its place, set off its second
    // stage there (10 of the `Building` row's `BunkerBuster`). It falls to
    // that, and not to the aftershock's final strike alone (750).
    #[test]
    fn a_bunker_buster_on_a_buildings_end_brings_it_down() {
        let place = Vec3::new(-2780.9, -0.65, 301.0);
        let turned = Quat::from_xyzw(0.0, 0.250_683_43, 0.0, 0.968_069_14);
        let (lo, hi) = (Vec3::new(-32.0, 0.0, -11.0), Vec3::new(32.0, 52.0, 15.0));
        let hit = |at: Vec3, radius, damage, least, cell: f32| {
            let e = Explosion {
                radius,
                damage,
                least,
                force: 300.0,
                kind: 0,
            };
            let d = m2_engine::durability::blast_distance(at, place, turned, lo, hi);
            of_explosion(e, at).at_distance(d) * cell
        };
        let end = Vec3::new(-2751.9, 0.4, 287.6);
        assert!(end.distance(place) > 31.0);
        let stages = hit(end, 8.0, 100.0, 0.0, 1.5) + hit(end, 8.0, 4095.0, 0.0, 10.0);
        assert!((stages - 41_100.0).abs() < 1.0, "{stages}");
        assert_eq!(hit(place, 2.0, 500.0, 150.0, 1.5), 750.0);
        // Past the end by more than its reach, it does nothing.
        let past = place + turned * Vec3::new(40.5, 1.0, 0.0);
        assert_eq!(hit(past, 8.0, 4095.0, 0.0, 10.0), 0.0);
    }

    #[test]
    fn an_rpg_blasts_with_its_explosion_frag_and_rocket_from_the_data() {
        let key = m2_assets::name_hash;
        let e = |radius, damage, least, kind: &str| Explosion {
            radius,
            damage,
            least,
            force: 500.0,
            kind: key(kind),
        };
        let db = Templates {
            names: HashMap::from([
                (0x8000_0001, "Explosion (Handheld RPG)".to_owned()),
                (0x8000_0002, "Explosion (Handheld RPG Frag)".to_owned()),
                (0x8000_0003, "RPG Rocket".to_owned()),
            ]),
            explosions: HashMap::from([
                (0x8000_0001, e(5.0, 200.0, 0.0, "Explosion")),
                (0x8000_0002, e(15.0, 300.0, 40.0, "Bullet")),
            ]),
            projectiles: HashMap::from([(
                0x8000_0003,
                m2_engine::durability::Projectile {
                    damage: 100.0,
                    kind: key("Rocket"),
                },
            )]),
            ..Templates::default()
        };
        let at = Vec3::new(1.0, 2.0, 3.0);
        let blasts = rocket_blasts(&db, at);
        let kinds: Vec<u32> = blasts.iter().map(|b| b.kind).collect();
        // The rocket itself is no blast: its own `Damage` goes to what it
        // struck (0x82296940).
        assert_eq!(kinds, [key("Explosion"), key("Bullet")]);
        assert!(blasts.iter().all(|b| b.at == at));
        // The frag still bites at 10 m: 300 x (1 - 10 / 15), and never
        // under its 40 within reach.
        assert!((blasts[1].at_distance(10.0) - 100.0).abs() < 1e-3);
        assert_eq!(blasts[1].at_distance(14.9), 40.0);
        // With none in the data: one blast of combat's own, taken in full.
        let none = rocket_blasts(&Templates::default(), at);
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].kind, 0);
    }

    #[test]
    fn the_compass_reads_the_camera_the_frame_is_seen_from() {
        // The free camera left looking north; she looks east, then
        // south-west, as the mouse turns her camera.
        let fly = FlyCamera {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
        };
        for yaw in [std::f32::consts::FRAC_PI_2, -2.4] {
            let p = Player::new(0.0, 0.0, yaw, None);
            let heading = view_heading(Some(&p), &fly);
            // The heading her view looks along (right-handed: down -z).
            let ahead = -p.view(60.0, 16.0 / 9.0).view.inverse().z_axis.truncate();
            let seen = ahead.x.atan2(ahead.z);
            assert!((heading - seen).abs() < 1e-4, "{heading} {seen}");
        }
        // Flying, the free camera's.
        assert_eq!(view_heading(None, &fly), 0.0);
    }

    #[test]
    fn a_blast_throws_light_props_not_heavy_ones() {
        let prop = |heavy| m2_engine::durability::PropPhysics { mass: None, heavy };
        let db = Templates {
            prop_physics: HashMap::from([(1, prop(false)), (2, prop(true))]),
            ..Templates::default()
        };
        // A café chair flies; a 20 t container stands.
        assert!(blown_loose(&db, 1));
        assert!(!blown_loose(&db, 2));
        // One the data gives no damage table row: thrown, as before.
        assert!(blown_loose(&db, 3));
    }
}

/// Her lens' share of the field of view after `dt` seconds from `lens`,
/// easing to her gun's share: `CrouchFov` aiming, `FOV` else, 1 for a gun
/// whose template says neither.
fn lens_step(
    lens: f32,
    feel: Option<m2_engine::weapons::CameraFeel>,
    aiming: bool,
    dt: f32,
) -> f32 {
    let want = match feel {
        Some(f) if aiming => f.aim_fov,
        Some(f) => f.fov,
        None => 1.0,
    };
    lens + (want - lens) * (LENS_EASE * dt).min(1.0)
}

#[cfg(test)]
mod lens_tests {
    use super::*;

    // The sniper rifle's record: its view narrows to half aiming, and
    // widens back to the whole lens when she lowers it.
    #[test]
    fn aiming_narrows_the_lens_to_its_guns_share() {
        let sniper = m2_engine::weapons::CameraFeel {
            fov: 1.0,
            aim_fov: 0.5,
            look: [0.8, 0.8],
            aim_look: [0.5, 0.5],
        };
        let mut lens = 1.0;
        for _ in 0..60 {
            lens = lens_step(lens, Some(sniper), true, 1.0 / 60.0);
        }
        assert!((lens - 0.5).abs() < 0.01, "{lens}");
        for _ in 0..60 {
            lens = lens_step(lens, Some(sniper), false, 1.0 / 60.0);
        }
        assert!((lens - 1.0).abs() < 0.01, "{lens}");
        assert_eq!(lens_step(0.7, None, true, 1.0), 1.0);
    }

    // A stepped scope (the 360's binocular camera with a scope's record):
    // up at its start, a notch multiplies by its rate over a quarter
    // second, held to its range; a second notch mid-step is dropped.
    #[test]
    fn the_scope_steps_by_its_multiplier() {
        let zoom = m2_engine::binocular_camera::ZoomParams {
            min: 4.0,
            max: 8.0,
            rate: 2.0,
            start: 4.0,
            continuous: false,
        };
        let dt = 1.0 / 60.0;
        let mut b = crate::binoculars::Binoculars::with(zoom, 0.0, 0.0);
        assert_eq!(b.zoom(), 4.0);
        b.step([0.0; 2], 0.0, 1, dt);
        b.step([0.0; 2], 0.0, 1, dt);
        for _ in 0..15 {
            b.step([0.0; 2], 0.0, 0, dt);
        }
        assert!((b.zoom() - 8.0).abs() < 1e-4, "{}", b.zoom());
        // At the top a notch in runs its quarter second against the
        // limit, and a notch out in that time is dropped (0x824BF888).
        b.step([0.0; 2], 0.0, 1, dt);
        assert_eq!(b.zoom(), 8.0);
        b.step([0.0; 2], 0.0, -1, dt);
        assert_eq!(b.zoom(), 8.0);
        for _ in 0..16 {
            b.step([0.0; 2], 0.0, 0, dt);
        }
        b.step([0.0; 2], 0.0, -1, dt);
        for _ in 0..16 {
            b.step([0.0; 2], 0.0, 0, dt);
        }
        assert!((b.zoom() - 4.0).abs() < 1e-4, "{}", b.zoom());
    }

    // Taking up a gun with the use key cues its set's `equip_pickup`;
    // walking over it (its rounds only) cues none.
    #[test]
    fn a_gun_taken_up_cues_its_pickup_sound() {
        let templates = m2_engine::Templates::default();
        let mut flights = crate::flights::Flights::default();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for walked in [true, false] {
            let mut combat = Combat::default();
            let pickup = crate::flights::Pickup {
                from: 0,
                what: crate::flights::Leaves {
                    weapon: Some(crate::combat::Weapon::Rpg),
                    gives: Some((crate::combat::Weapon::Rpg, 2)),
                    ..Default::default()
                },
                at: Vec3::ZERO,
                yaw: 0.0,
            };
            take_up(
                &mut combat,
                &mut flights,
                &templates,
                &mut player,
                pickup,
                walked,
            );
            let cued = combat
                .take_sounds()
                .iter()
                .filter(|s| matches!(s, crate::combat::Sound::Pickup { .. }))
                .count();
            assert_eq!(cued, usize::from(!walked));
        }
    }
}

#[cfg(test)]
mod picture_tests {
    use super::Picture;

    #[test]
    fn a_frame_draws_the_lights_in_view_in_their_order_and_the_nearest_of_too_many() {
        use m2_math::glam::Vec3;
        use m2_render::{POINT_LIGHTS, PointLight, View};
        let view = View::perspective(Vec3::ZERO, Vec3::Z, 1.0, 1.0, 0.1, 1000.0);
        let lamp = |z: f32| PointLight {
            position: Vec3::new(0.0, 0.0, z),
            color: Vec3::ONE,
            inner: 0.0,
            outer: 3.0,
        };
        let at = |lights: Vec<PointLight>| {
            super::lights_in_view(&view, Vec3::ZERO, lights).map(|l| l.position.z)
        };
        // One behind the camera is left out, one whose reach comes into
        // view is not.
        assert_eq!(
            at(vec![lamp(50.0), lamp(-50.0), lamp(20.0), lamp(-1.0)])[..4],
            [50.0, 20.0, -1.0, 0.0]
        );
        let many: Vec<_> = (0..60).rev().map(|i| lamp(10.0 + i as f32)).collect();
        let drawn = at(many);
        assert_eq!(drawn[0], 10.0 + (POINT_LIGHTS - 1) as f32);
        assert_eq!(drawn[POINT_LIGHTS - 1], 10.0);
    }

    #[test]
    fn view_distance_draws_a_quarter_to_all_of_the_usual_reach() {
        use super::view_distance_scale;
        assert_eq!(view_distance_scale(100.0), 1.0);
        assert_eq!(view_distance_scale(10.0), 0.25);
        assert_eq!(view_distance_scale(0.0), 0.25);
        assert_eq!(view_distance_scale(55.0), 0.625);
    }

    #[test]
    fn brightness_runs_from_half_to_one_and_a_half_and_shadows_can_go() {
        let lit = |p: Picture| {
            let mut l = m2_render::Lighting {
                shadow_distance: 120.0,
                ..Default::default()
            };
            p.apply(&mut l);
            (l.grade.x, l.shadow_distance)
        };
        assert_eq!(lit(Picture::default()), (1.0, 120.0));
        let bright = Picture {
            brightness: 100.0,
            ..Picture::default()
        };
        assert_eq!(lit(bright).0, 1.5);
        // A straight line between: 0.75 and 1.25 at the quarters.
        for (b, k) in [(25.0, 0.75), (75.0, 1.25)] {
            let p = Picture {
                brightness: b,
                ..Picture::default()
            };
            assert_eq!(lit(p).0, k);
        }
        let dark = Picture {
            brightness: 0.0,
            shadows: false,
        };
        assert_eq!(lit(dark), (0.5, 0.0));
    }
}

/// The cover service (0x822CC020): for each soldier who asked this tick, the
/// best spot among the cover hints of the objects within the search radius
/// of him ([`m2_engine::ai_cover`]), from the threat he named, away from
/// his fellow soldiers (at most 15); none found, he asks again after
/// [`m2_engine::ai_mover::ASK_AGAIN`]. Rays are the physics' (the program's
/// own filters are not modelled); the threat's eye is taken 1.3 m over
/// where she stands (inferred).
fn serve_cover(world: &m2_engine::World, people: &mut crate::npc::People) {
    crate::npc::fight_time::time(crate::npc::fight_time::COVER, || {
        serve_cover_untimed(world, people)
    });
}

fn serve_cover_untimed(world: &m2_engine::World, people: &mut crate::npc::People) {
    use m2_engine::ai_cover::{self, Placed, Request};
    let asks: Vec<(usize, Vec3, Vec3)> = people
        .npcs
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((i, n.character.position, n.cover_ask?)))
        .collect();
    for (i, centre, threat) in asks {
        let avoid: Vec<Vec3> = people
            .npcs
            .iter()
            .enumerate()
            .filter(|&(j, n)| j != i && n.alive && n.soldier)
            .map(|(_, n)| n.character.position)
            .filter(|p| p.distance(centre) < ai_cover::SEARCH * 2.0)
            .take(15)
            .collect();
        let req = Request {
            centre,
            radius: ai_cover::SEARCH,
            threat: threat + Vec3::Y * 1.3,
            avoid,
        };
        let mut cands = Vec::new();
        // Each candidate's cover object, for its claim.
        let mut objects: Vec<u32> = Vec::new();
        // And its hint's `CoverAnimation`, for the combat mover.
        let mut kinds: Vec<u8> = Vec::new();
        for (o, _) in world.near(centre, ai_cover::SEARCH) {
            let p = &world.index.objects[o];
            let Some(hints) = world.index.template_db.cover_hints.get(&p.template) else {
                continue;
            };
            let Some(model) = world.object_model(o) else {
                continue;
            };
            let placed = Placed {
                position: p.position,
                rotation: p.rotation,
                bounds: model.bounds,
            };
            for h in hints {
                let c = ai_cover::candidates(&req, &placed, h);
                objects.extend(std::iter::repeat_n(o as u32, c.len()));
                kinds.extend(std::iter::repeat_n(h.animation, c.len()));
                cands.extend(c);
            }
        }
        let physics = &world.physics;
        let ground = |at: Vec3| {
            physics
                .cast_ray(at + Vec3::Y * 0.5, -Vec3::Y, 2.0)
                .map(|(d, _)| at.y + 0.5 - d)
        };
        let blocked = |a: Vec3, b: Vec3| {
            let to = b - a;
            physics
                .cast_ray(a, to, to.length())
                .is_some_and(|(d, _)| d < to.length() - 0.05)
        };
        let picked = ai_cover::choose_index(&req, &cands, ground, blocked);
        // As he starts for it, he claims it (0x822C7CF0 -> 0x822EDA60), and
        // again each update for 2 s ([`crate::npc::People`]): refused, the
        // spot goes into his list for 10 s and he has none.
        let found = picked.and_then(|(at, k)| {
            let object = objects[k];
            if people.cover_claims.claim(i as u32, object, centre, at) {
                Some((at, object, kinds[k]))
            } else {
                eprintln!(
                    "people: {:08x} cover at {at:.1} refused: claimed by another",
                    people.npcs[i].spawn.unwrap_or(u32::MAX)
                );
                people.npcs[i].destination_refused(at);
                None
            }
        });
        let n = &mut people.npcs[i];
        n.cover_ask = None;
        n.cover_claim = found.map(|(_, object, _)| (object, 0.0));
        n.cover_kind = found.map_or(0, |(_, _, kind)| kind);
        // The spot's actions (0x822CCBD0's fill): its side, inferred as the
        // way its lean point lies from it, facing the threat (to his left:
        // the test 0x822ED520 taken as true).
        n.cover_clips = picked.map_or([0; 3], |(at, k)| {
            let f = (threat - at).with_y(0.0).normalize_or(Vec3::Z);
            let left_axis = Vec3::new(-f.z, 0.0, f.x);
            let left = cands[k]
                .lean
                .is_some_and(|l| (l - at).with_y(0.0).dot(left_axis) > 0.0);
            m2_engine::ai_mover::spot_clips(n.cover_kind, left)
        });
        let found = found.map(|(at, _, _)| at);
        n.cover_spot = found;
        if let Some(at) = found {
            eprintln!(
                "people: {:08x} takes cover at {at:.1} ({} spots looked at)",
                n.spawn.unwrap_or(u32::MAX),
                cands.len()
            );
        }
    }
}

/// What a vehicle is, as its `ObjectHint` has it
/// ([`crate::npc::VEHICLE_HINT`] for any word it lacks).
fn vehicle_hint(t: &m2_engine::tuning::VehicleTuning) -> m2_engine::ai_target::Hint {
    let d = crate::npc::VEHICLE_HINT;
    m2_engine::ai_target::Hint {
        kind: t.kind.map_or(d.kind, |k| k.0),
        domain: t.kind.map_or(d.domain, |k| k.1),
        armour: t.armour.unwrap_or(d.armour),
    }
}

/// How much of a threat a vehicle is to a soldier on foot: its mounted
/// weapons' `WeaponHint`s' best rating, 0.6 at the least
/// ([`m2_engine::ai_target::threat`], 0x822EC430).
fn vehicle_threat(spec: &m2_engine::vehicle::VehicleSpec) -> f32 {
    let hints = spec.armed.iter().filter_map(|m| m.weapon.hint.as_ref());
    m2_engine::ai_target::threat(hints, m2_engine::ai_target::HUMAN, 0.0, true)
}

/// The look's turn a frame that counts as the stick pushed all the way, a
/// second (Invented: the alpha's look is a turn, not the stick's push; a
/// half turn a second is taken as full).
const LIMP_LOOK_FULL: f32 = std::f32::consts::PI;

/// Her look's turn this step (`dt` seconds) as the ragdoll camera's stick
/// ([`LIMP_LOOK_FULL`] a second is full). The stick's +x turns the
/// heading down; the look's +x turns it up.
pub fn limp_stick(look: Vec2, dt: f32) -> [f32; 2] {
    let full = (LIMP_LOOK_FULL * dt).max(1e-6);
    [
        (-look.x / full).clamp(-1.0, 1.0),
        (look.y / full).clamp(-1.0, 1.0),
    ]
}

/// `--ragdoll-check`: the ragdoll camera driven the way the game drives
/// it ([`limp_stick`]) by a scripted look, offscreen and without a world,
/// against #721's 360 numbers. Prints `ragdoll-check: PASS ...` or
/// `FAIL ...` lines and `ragdoll-check: RESULT PASS` (or `FAIL`); whether
/// all passed.
pub fn ragdoll_check() -> bool {
    use m2_engine::ragdoll_camera::{DISTANCE, RagdollCamera};
    let dt = 1.0 / 60.0;
    let mut ok = true;
    let mut line = |pass: bool, what: String| {
        ok &= pass;
        eprintln!(
            "ragdoll-check: {} {what}",
            if pass { "PASS" } else { "FAIL" }
        );
    };
    let run = |c: &mut RagdollCamera, look: Vec2, seconds: f32| {
        for _ in 0..(seconds / dt).round() as usize {
            c.look(limp_stick(look, dt));
            c.step(dt);
        }
    };
    let deg = |r: f32| r.to_degrees();
    let mut c = RagdollCamera::start(0.0);
    c.step(dt);
    let (eye, _) = c.view(Vec3::ZERO);
    let (yaw, pitch) = c.angles();
    line(
        (deg(pitch) - 45.0).abs() < 0.01 && yaw == 0.0,
        format!(
            "start: heading {:.2} deg, pitch {:.2} deg down (360: the camera before's heading, 45 down)",
            deg(yaw),
            deg(pitch)
        ),
    );
    line(
        (eye.length() - DISTANCE).abs() < 1e-4,
        format!("start: {:.3} m from her body (360: 4)", eye.length()),
    );
    // The look turning right as fast as counts as full stick, 10 s.
    let full = std::f32::consts::PI * dt;
    run(&mut c, Vec2::new(-full, 0.0), 10.0);
    line(
        (deg(c.angles().0) + 25.0).abs() < 0.05,
        format!(
            "full right 10 s: heading {:.2} deg (360: -25)",
            deg(c.angles().0)
        ),
    );
    run(&mut c, Vec2::new(0.0, full), 10.0);
    line(
        (deg(c.angles().1) - 20.0).abs() < 0.05,
        format!(
            "full up 10 s: pitch {:.2} deg down (360: 45 - 25 = 20)",
            deg(c.angles().1)
        ),
    );
    run(&mut c, Vec2::ZERO, 10.0);
    let (yaw, pitch) = c.angles();
    line(
        deg(yaw).abs() < 0.05 && (deg(pitch) - 45.0).abs() < 0.05,
        format!(
            "let go 10 s: heading {:.2}, pitch {:.2} deg down (360: back to 0, 45)",
            deg(yaw),
            deg(pitch)
        ),
    );
    let mut low = RagdollCamera {
        pitch: 82f32.to_radians(),
        ..RagdollCamera::start(0.0)
    };
    run(&mut low, Vec2::new(0.0, -full), 10.0);
    line(
        (deg(low.angles().1) - 85.0).abs() < 0.01,
        format!(
            "from 82 down, full down 10 s: pitch {:.2} deg down (360: held at 85)",
            deg(low.angles().1)
        ),
    );
    eprintln!("ragdoll-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
    ok
}

/// While her body lies limp, the 360's ragdoll camera
/// ([`m2_engine::ragdoll_camera`]) takes over from her chase camera,
/// starting from its heading, and looks at her body's first node; once
/// she is up, her chase camera is back.
fn limp_camera(field: &mut Field<'_>, look: Vec2, dt: f32) {
    let p = &mut *field.player;
    let at = p
        .ragdoll
        .and_then(|id| field.physics.ragdoll_nodes(id))
        .and_then(|n| n.first().map(|m| m.w_axis.truncate()));
    let Some(at) = at else {
        p.limp_camera = None;
        p.limp_view = None;
        return;
    };
    let heading = p.yaw;
    let c = p
        .limp_camera
        .get_or_insert_with(|| m2_engine::ragdoll_camera::RagdollCamera::start(heading));
    c.look(limp_stick(look, dt));
    c.step(dt);
    p.limp_view = Some(c.view(at));
}

/// Steps vehicle `v`'s fake wheels ([`m2_engine::fake_wheel`]), binding
/// them from its template on its first step: each casts down from the top
/// of its travel, past its own vehicle, and hangs to what it meets.
fn step_fake_wheels(
    world: &m2_engine::World,
    v: &mut crate::scene::ParkedVehicle,
    id: m2_engine::VehicleId,
    dt: f32,
) {
    let fake = v.fake_wheels.get_or_insert_with(|| {
        let records = world
            .index
            .template_db
            .fake_wheels_for(&v.spec.label, v.spec.model);
        let bound = m2_engine::fake_wheel::bind_all(records, &v.spec);
        if !bound.is_empty() {
            eprintln!(
                "fake wheels: {}: {} of {} bound",
                v.spec.label,
                bound.len(),
                records.len()
            );
        }
        bound
    });
    if fake.is_empty() {
        return;
    }
    let Some(at) = world.physics.vehicle_transform(id) else {
        return;
    };
    let speed = world.physics.vehicle_rolling(id);
    for w in fake {
        let (from, down, reach) = w.ray();
        let hit = world
            .physics
            .cast_ray_past(
                at.transform_point3(from),
                at.transform_vector3(down),
                reach,
                id,
            )
            .map(|(d, _)| d);
        w.settle(hit, speed, dt);
    }
}

/// What a vehicle nobody drives is asked: nothing.
///
/// From the 360 code: when its rider gets out, moves seats or (an AI)
/// leaves (0x8229EA68 from the exit 0x822A0F58, the seat move 0x822A7198
/// and 0x822A2648; the `EnterSeat` and `Seated` states' exits
/// 0x82443DE0, 0x82444270; the AI's 0x822D2E80), message 0x6C5F1491 goes
/// to all three vehicle control queues (0x831B7420, 0x831B81D0,
/// 0x831BA408). Each vehicle controller's handler zeroes every input it
/// keeps on it: the car's steer, throttle, brake, handbrake and look
/// (0x82189AC8: +0x28..+0x38 of its sim), and the others' (0x82188280,
/// 0x8218C018, 0x82194298). No brake or handbrake is set. So it rolls on
/// with no throttle, slowed by its tyres' rolling friction
/// ([`m2_engine::tuning::Tyres::slowing`]), and a helicopter's lift is 0.
///
/// This replaces the alpha's invented rule (`parked`: brake hard to a stop
/// and hold, even on a hill).
pub fn driverless_controls() -> VehicleControls {
    VehicleControls::default()
}

/// Holds vehicle `v` where it stands while it is farther than `hold` from
/// `focus` or asleep on its patrol ([`crate::traffic::Traffic::asleep`]),
/// and lets it go once it is neither and the ground under it is in.
pub(crate) fn hold_far(
    physics: &mut Physics,
    traffic: &crate::traffic::Traffic,
    v: &crate::scene::ParkedVehicle,
    id: m2_engine::VehicleId,
    focus: Vec3,
    hold: f32,
) {
    let Some(at) = physics.vehicle_transform(id).map(|m| m.w_axis.truncate()) else {
        return;
    };
    let far = at.distance(focus);
    if far > hold || traffic.asleep(v) {
        physics.hold_vehicle(id, true);
    } else if far < hold - HOLD_SLACK
        && physics.vehicle_held(id)
        // A boat floats on the sea, whatever is under it.
        && ((v.spec.is_boat() && physics.sea_at(at.x, at.z).is_some())
            || physics
                .cast_ray_past(at + Vec3::Y, Vec3::NEG_Y, HOLD_GROUND, id)
                .is_some())
    {
        physics.hold_vehicle(id, false);
    }
}

/// The last of a tick's driving, after every AI driver: parks what the
/// scripts took off its patrol and clears the inputs of the rest of `idle`,
/// each only if nobody drove it.
pub(crate) fn settle_undriven(
    physics: &mut Physics,
    traffic: &mut crate::traffic::Traffic,
    idle: &[m2_engine::VehicleId],
) {
    traffic.park_ordered(physics);
    clear_undriven(physics, idle);
}

/// Steers the vehicle a hijack's scripts turn (`steer`: which, and how far,
/// left positive), unless she drives it (`driven`) or it is a helicopter.
/// Called after every AI driver, a pursuit's ([`crate::pursuers`]) too.
///
/// From the 360 code: `Vehicle.StartTankHijackMotion` (0x82348020) posts the
/// steering input 0x3483DBF1 at -0.2 once, and the tank's handler
/// (0x82194298) keeps it until the next one. Inferred: nothing else drives
/// it meanwhile, as the script that calls it turns the crewman's AI off
/// first, so ours is overruled here.
fn hold_hijack_steer(
    physics: &mut Physics,
    vehicles: &[crate::scene::ParkedVehicle],
    driven: Option<usize>,
    steer: Option<(m2_engine::VehicleId, f32)>,
) {
    let steered = |id| {
        (vehicles.iter().enumerate())
            .any(|(i, v)| v.id == Some(id) && driven != Some(i) && !v.spec.is_helicopter())
    };
    if let Some((id, steer)) = steer.filter(|s| steered(s.0)) {
        physics.drive(
            id,
            VehicleControls {
                steer,
                ..driverless_controls()
            },
        );
    }
}

/// Clears the inputs ([`driverless_controls`]) of those of `idle` that no
/// driver has driven since the last step.
///
/// From the 360 code: a car's handler keeps each input until the next
/// message for it (0x82189AC8), and the message that clears them comes only
/// as a driver leaves. Before, every car was cleared each tick and then
/// driven by its AI: each clearing put its front wheels straight
/// (`SteerNoInputInertia` 0) and its AI's steering turned them one tick's
/// swing, a few degrees, so AI cars could hardly turn; and it held the
/// gearbox out of reverse.
fn clear_undriven(physics: &mut Physics, idle: &[m2_engine::VehicleId]) {
    for &id in idle {
        if !physics.driven_now(id) {
            physics.drive(id, driverless_controls());
        }
    }
}

/// Tells every vehicle whether she rides it, in any seat: `hers` alone
/// ([`Physics::set_player_aboard`]; the 360 sets it as a vehicle's riders
/// change, 0x82185408). Whoever drives the others: a pursuit's car she took
/// and left is its AI's again, with none of what a player aboard adds.
fn tell_aboard(
    physics: &mut Physics,
    vehicles: &[crate::scene::ParkedVehicle],
    hers: Option<usize>,
) {
    for (i, v) in vehicles.iter().enumerate() {
        if let Some(id) = v.id {
            physics.set_player_aboard(id, hers == Some(i));
        }
    }
}

/// Her body, while others can't walk through it
/// ([`crate::npc::People::make_solid`]): on her feet, riding nothing and
/// getting into nothing.
fn solid_hero<'a, B>(
    player: &'a mut Player,
    boarding: &Option<B>,
) -> Option<&'a mut m2_engine::Character> {
    let free = player.landed
        && player.driving.is_none()
        && boarding.is_none()
        && !player.seated
        && !player.down
        && player.ragdoll.is_none();
    player.character.person = None;
    free.then_some(&mut player.character)
}

/// The people in the world's queries this frame: those on foot,
/// upright (not limp), and the riders of seats that keep their bodies
/// in the world (`bIsRiderVulnerable`); gunners' sight lines and
/// vehicles' looks ahead meet them ([`m2_engine::gunner_aim`]).
fn query_people(
    people: &crate::npc::People,
    riders: &[crate::hijack::Rider],
    vehicles: &[crate::scene::ParkedVehicle],
) -> Vec<m2_engine::gunner_aim::PersonBody> {
    people
        .npcs
        .iter()
        .filter(|n| n.alive && n.ragdoll.is_none())
        .map(|n| {
            m2_engine::gunner_aim::PersonBody::standing(
                n.character.position,
                n.character.radius,
                n.character.height,
            )
        })
        .chain(riders.iter().filter_map(|r| {
            let v = vehicles.get(r.vehicle).filter(|_| r.prop.is_none())?;
            let seats = v.spec.seating.as_ref()?;
            let seat = &seats.seats[seats.seat(r.seat)?];
            seat.flags
                .rider_vulnerable
                .then(|| m2_engine::gunner_aim::PersonBody::seated(r.frame, r.body))
        }))
        .collect()
}
