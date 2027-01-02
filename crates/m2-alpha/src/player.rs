//! The player on foot: Jennifer walking the island under the character
//! controller, with a third-person camera behind her.

use m2_engine::on_foot::{self, AimLegs, HumanMotion, Pace, RunStop, Start, StopEvent, Turn};
use m2_engine::pad_camera::PITCH_RANGE;
use m2_engine::{Character, Gait, GpuModel, Physics, VehicleId, VehicleSpec};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};
use m2_render::View;

use crate::binoculars::Binoculars;
use crate::combat::{Trigger, Weapon};
use crate::config::CameraConfig;
use crate::held::{InHand, Moves, Phase, Switch};
use crate::input::{Action, Input};
use crate::npc::FightClips;
use crate::scene::{Carry, Rig};

/// Movement speeds, m/s, inside the bands the game's clips move at.
/// Seconds the mouse must be still before the chase camera swings back
/// behind the vehicle.
const CHASE_HOLD: f32 = 1.5;
/// Jennifer's walk, run and sprint, m/s: her template's
/// `UprightWalkSpeed`, `UprightJogSpeed` and `UprightRunSpeed` (from the
/// 360 code's field names; that the alpha's three keys are those three
/// paces is inferred). Another hero's are these scaled by their
/// template's speeds against hers ([`Player::hero_speeds`]).
const WALK: f32 = 2.0;
const RUN: f32 = 5.0;
const SPRINT: f32 = 7.0;
pub const SPEEDS: [f32; 3] = [WALK, RUN, SPRINT];
/// Jennifer's `_HumanPhysics` (her template `Jen`, read in round 1 of
/// the animation thread), for a player whose template isn't read.
pub const JENNIFER: HumanMotion = HumanMotion {
    jump_height: 1.0,
    gravity: 16.5,
    max_rotation: 700.0,
    max_air_speed: 12.0,
    paces: [2.0, 5.0, 7.0, 12.0],
    crouch_walk: 1.5,
    capsule_radius: 0.4,
    capsule_height: 1.8,
    falls: on_foot::HERO_FALLS,
    mass: 100.0,
    strength: m2_engine::physics::CHARACTER_STRENGTH,
};
/// How far the body's heading `body` is from the feet's `feet`, the
/// short way round (radians, -pi..pi).
fn feet_off(feet: f32, body: f32) -> f32 {
    let d = (body - feet).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d - std::f32::consts::TAU
    } else {
        d
    }
}

/// A player's feet standing unaimed: from `feet` toward the body's
/// heading `body` by at most `rate` × `dt` (radians), the short way round,
/// landing on it.
///
/// From the 360 code: the standing locomotion (`LocoNode_StepStanding`
/// 0x82809D60, state 0, aim flag +0x15EC clear) for a player (+0x15F1,
/// set at init 0x82804AE8 from the players' table 0x83657FA8) moves the
/// feet's heading (+0x1584) toward the body's at +0x15A4, the template's
/// `_HumanPhysics` +0x54 (`MaxRotationSpeed`) in radians (init), with no
/// turn clip; other people turn round on their feet
/// ([`on_foot::Shuffle::begin_unaimed`]).
fn feet_follow(feet: f32, body: f32, rate: f32, dt: f32) -> f32 {
    let d = feet_off(feet, body);
    let step = rate * dt;
    if d.abs() <= step {
        body
    } else {
        feet + step.copysign(d)
    }
}
/// An action clip that doesn't loop hands back to her gait when it ends,
/// as a landing does: from the 360 code, the human animation driver posts
/// `Complete` (0xB6741F78) when the graph reports a non-looping action
/// clip has reached its end, and the state table's `Complete` takes the
/// action to `Idle` (Xenia: `JumpLandStationary` 0.49 s, the clip's
/// length); the fade into the gait is then the blend table's
/// ([`m2_engine::blend::time`], 0x8241FCA8: 0.2 s from a bash). A bash, a
/// subdue and a weapon pickup are such actions.
fn action_done(t: f32, length: f32) -> bool {
    t >= length
}
/// Speed (m/s) over which she changes a clip on the run (`ReloadRun`),
/// and over which a standing landing gives way as she sets off.
/// Invented: the 360 gates her move by the action instead (a standing
/// landing, `JumpLandStationary`, lets her move only once it ends; #962
/// ports that gate), and its take-off and landing picks are the state
/// table's ([`m2_engine::human_state`]).
const SET_OFF: f32 = 1.0;
/// When a state layer goes: how far under her feet her floor is looked
/// for, and how near the floor after must be to the floor before for it
/// to be the same one, metres. Invented.
const FLOOR_LOOK: f32 = 60.0;
const FLOOR_SAME: f32 = 0.25;
/// Water depths, metres, for finding water to swim in and shallows to
/// make for: out of the depth of a 1.8 m capsule (half its height,
/// [`on_foot::swim::enters_water`], the 360's rule, 0x82171330), and
/// shallow enough to stand in (invented: a little under that). Who
/// swims and who stands is the 360's rule on the person's own position
/// ([`on_foot::swim`]); these only steer the test bot and the people's
/// search for a shore, which the 360's swimming AI was not read for.
pub const SWIM_START: f32 = 0.9;
/// The swimming speeds a template that gives none has, m/s: walk, jog, run
/// and sprint. From the 360 code: `_HumanPhysics`'s registered defaults
/// for `SwimWalkSpeed`, `SwimJogSpeed`, `SwimRunSpeed` and
/// `SwimSprintSpeed` (0x823EAE98: 1, 2, 3 and 5; Jennifer's own are the
/// same, and every soldier template read gives 2 to jog).
pub const SWIM_SPEEDS: [f32; 4] = [1.0, 2.0, 3.0, 5.0];

/// How far over the ground the alpha's character controller holds a
/// person, m (`physics.rs`'s controller offset).
pub const CONTROLLER_GAP: f32 = 0.02;

/// How far a person's model is lowered in stance `stance`, m: the 360's
/// drop ([`m2_engine::blend::stance_drop`]) less what its proxy holds them
/// up by over the alpha's controller ([`m2_engine::blend::PROXY_KEEP`],
/// [`CONTROLLER_GAP`]), so their feet sit as deep as on the 360.
pub fn model_drop(stance: &str) -> f32 {
    let drop = m2_engine::blend::stance_drop(stance);
    if drop > 0.0 {
        (drop - (m2_engine::blend::PROXY_KEEP - CONTROLLER_GAP)).max(0.0)
    } else {
        0.0
    }
}

/// Her `CarryWalkSpeed` and `CarryJogSpeed` when her template gives
/// none: `_HumanPhysics`'s registered defaults (0x823EAE98: 1.5 and 2.9).
pub const CARRY_PACES: [f32; 2] = [1.5, 2.9];

/// The gait whose carry clip she plays moving `moved` m/s carrying
/// someone ([`m2_engine::blend::carry_gait`]): standing, the walk, or the
/// jog ([`crate::held::Moves::carry_clip`] plays its one clip for the jog
/// and up).
fn carry_gait(paces: [f32; 2], moved: f32) -> Gait {
    use m2_engine::blend::LocoGait;
    match m2_engine::blend::carry_gait(paces, moved) {
        LocoGait::Still => Gait::Idle,
        LocoGait::Walk => Gait::Walk,
        _ => Gait::Run,
    }
}
/// The jog among them: people's pace as they swim ashore (inferred: the
/// middle pace, as hers when neither walking nor sprinting).
pub const SWIM_SPEED: f32 = SWIM_SPEEDS[1];
/// Of the gap to her stance's camera offsets, kept each sixtieth of a
/// second (0x824C3158: 0.85 at 0x820D2F64).
const CAMERA_EASE_KEEP: f32 = 0.85;
/// The auto-look's target: within this of the view (its dot,
/// 0x82DE8C28), more than this far off for the pitch to follow it,
/// metres (0x820C77A4), and the yaw turned on to it within this,
/// radians (5 degrees, 0x82DE6D78 x 0x820BAF84).
const LOOK_LOCK_COS: f32 = 0.95;
const LOOK_LOCK_NEAR: f32 = 2.0;
const LOOK_LOCK_YAW: f32 = 5.0 * std::f32::consts::PI / 180.0;
/// The yaw's pull is taken (1, else 0) when the target's speed across the
/// view, squared, is under this as she aims in: under 0.5 m/s (0x824C4B70,
/// 0x820DABDC).
const LOOK_LOCK_DRIFT_SQ: f32 = 0.25;
/// How the chase camera follows a vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChaseRig {
    /// The point it turns about, model space.
    pub pivot: Vec3,
    /// How far behind that point it sits, metres.
    pub distance: f32,
    /// Where it looks when the drive starts (radians, up positive), if the
    /// vehicle says, and how far down and up it may look.
    pub pitch: Option<f32>,
    pub pitch_range: (f32, f32),
    /// It stays where the player aims, as a turret does, rather than
    /// swinging back behind the vehicle once it moves.
    pub follows_aim: bool,
    /// The crosshair (and the gun's aim) sits at the game's reticle, above
    /// the screen's middle ([`Player::reticle_lift`]), not on the camera's
    /// line.
    pub aims_high: bool,
    /// A car's or a boat's 360 camera preset: its drift back behind it and
    /// its pitch, as the 360's ([`m2_engine::pad_camera::CarFollow`]).
    pub car: Option<m2_engine::pad_camera::CarPreset>,
    /// A helicopter's 360 camera: its view follows it with lag and leans
    /// with it ([`m2_engine::pad_camera::HeliFollow`]).
    pub heli: Option<m2_engine::pad_camera::HeliLookTuning>,
    /// A tank seat's `CameraTank`: its view lines up behind the hull while
    /// she drives and eases back inside its pitch limits, which are about
    /// the hull's pitch ([`m2_engine::pad_camera::TankView`]), and its
    /// place goes by the pitch ([`m2_engine::pad_camera::TankRig`]).
    pub tank: Option<m2_engine::pad_camera::TankRig>,
}

/// What a vehicle's camera takes besides the turn: the drive axis (the
/// pad's A less X, not the left stick, -1..=1,
/// [`crate::drive_controls::Asked::camera_drive`]) and, on the pad, a tank
/// camera's eased look inputs and pitch stick
/// ([`m2_engine::pad_camera::TankView`]); and the camera reset (R3, the layouts' `reset camera`: the seat controls 0x8242E7A0
/// post 0x5D4C76BF to the camera as button 22 is let go).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChaseDrive {
    pub drive: f32,
    pub stick: Option<[f32; 3]>,
    pub reset: bool,
    /// The car's camera mode pressed (d-pad right, the layouts' `camera
    /// mode`; the PC's view switch), and R3 held (in the in-car view, it
    /// looks back), [`m2_engine::pad_camera::FirstPerson`].
    pub view_switch: bool,
    pub look_back: bool,
}

impl ChaseDrive {
    /// What `intent` and the drive axis it asked for
    /// ([`crate::drive_controls::asked`]) tell the camera.
    pub fn of(intent: &Intent, drive: crate::drive_controls::CameraDrive) -> Self {
        Self {
            drive: drive.axis(),
            stick: intent.tank_stick,
            reset: intent.camera_reset,
            view_switch: intent.view_switch,
            look_back: intent.look_back,
        }
    }
}

impl ChaseRig {
    /// `spec`'s: its template's tank camera (about the point over its hull
    /// and as far back as the template says, looking a little down, staying
    /// where the turret aims), else 2 m above its origin and back by about
    /// its length, swinging back behind it unless it runs on tracks.
    ///
    /// **Invented:** where only a gunner's or a passenger's seat has the tank
    /// camera (a LAV III), the driver gets it too. The 360 picks by the seat
    /// (0x8243EAC0); which camera it gives that driver was not looked up.
    pub fn of(spec: &VehicleSpec) -> Self {
        // A helicopter's: as far back as its template says (field
        // ee30a43d; inferred), looking down its `DefaultPitch`, from above
        // its hub height.
        if let Some((distance, pitch)) = spec.tuning.chase.filter(|_| spec.is_helicopter()) {
            return Self {
                pivot: Vec3::Y * (spec.bounds.1.y * 0.6),
                distance,
                pitch: Some(-pitch),
                // Its camera's limits ([`m2_engine::pad_camera::HeliLook`]).
                pitch_range: spec
                    .tuning
                    .heli_camera
                    .map_or((-1.2, 0.9), |h| h.pitch_up()),
                follows_aim: false,
                aims_high: false,
                car: None,
                heli: spec.tuning.heli_camera,
                tank: None,
            };
        }
        match spec.tuning.camera {
            Some(c) => Self {
                pivot: Vec3::from(c.rig.focus),
                distance: c.rig.distance,
                pitch: Some(c.pitch),
                pitch_range: c.pitch_range,
                follows_aim: true,
                aims_high: true,
                car: None,
                heli: None,
                tank: Some(c.rig),
            },
            None => {
                // A car or a boat with its 360 camera preset: its
                // `DefaultPitch` and the camera's pitch limits
                // ([`m2_engine::pad_camera::CAR_PITCH_LIMITS`]).
                let car = spec.tuning.car_camera.filter(|_| !spec.tracked);
                let [low, high] = m2_engine::pad_camera::CAR_PITCH_LIMITS;
                Self {
                    pivot: Vec3::Y * 2.0,
                    distance: (spec.bounds.1.z - spec.bounds.0.z) * 0.9 + 3.0,
                    pitch: car.map(|c| c.default_pitch),
                    pitch_range: if car.is_some() {
                        (low, high)
                    } else {
                        (-1.2, 0.9)
                    },
                    follows_aim: spec.tracked,
                    aims_high: false,
                    car,
                    heli: None,
                    tank: None,
                }
            }
        }
    }

    /// For a seat with a turret camera of its own on `spec`, which looks
    /// between `pitch` (radians, up positive). **Invented:** where that
    /// camera sits is not ported; on a vehicle with a tank camera too, it is
    /// put over the turret ring.
    pub fn turret_seat(mut self, spec: &VehicleSpec, pitch: (f32, f32)) -> Self {
        self.car = None;
        self.heli = None;
        if let Some(tank) = self.tank.take() {
            let ring = spec.pivot.unwrap_or(Vec3::ZERO).with_x(0.0);
            self.pivot = ring + Vec3::Y * tank.focus_rise;
        }
        self.pitch_range = pitch;
        self
    }
}

/// Ticks the world must have been quiet before she lands: a building's
/// collision can arrive a few frames after the ground under it.
pub(crate) const SETTLED: u8 = 3;
/// Ticks she waits for the world to stop coming in before she lands
/// anyway (ten seconds; invented: models that never load hold no one up).
const LAND_WAIT: u16 = 600;

/// Put down at a height ([`Player::drop_at`]), she lands on what is under
/// a point this far above it, found within this far down: the floor or
/// ground there rather than a roof or deck over it (inferred, as
/// [`crate::npc`] lands people at their posts).
const LAND_ABOVE: f32 = 2.0;
const LAND_REACH: f32 = 60.0;

/// The height of what she would stand on put down at `at`: a boat's deck,
/// not its outer hull over it ([`Physics::cast_ray_footing`]).
fn footing(physics: &Physics, at: Vec3) -> Option<f32> {
    let from = at + Vec3::Y * LAND_ABOVE;
    physics
        .cast_ray_footing(from, -Vec3::Y, LAND_REACH)
        .map(|d| from.y - d)
}

/// How a climb holds her on a ladder this tick ([`crate::ladders`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderPose {
    pub feet: Vec3,
    /// Radians, 0 along +Z.
    pub facing: f32,
    /// The clip she plays, by hash.
    pub clip: u32,
    /// Counts the climb's steps: a new one starts its clip again.
    pub step: u32,
}

/// What the player asks for this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intent {
    /// Camera-relative: x right, y forward, each -1..=1 on its own: at
    /// the wheel the steering and the pedals, which don't share a push
    /// (the 360's car takes its throttle, brake and steering as separate
    /// inputs); on foot she walks the way it points ([`Intent::walking`]).
    pub movement: Vec2,
    /// The left stick's along and A less X (or the keys' forward less
    /// back), apart, for a tank's throttle ([`crate::tank_pad`]); none in
    /// an intent not read from [`Input`], whose tank goes by `movement`.
    pub pedals: Option<[f32; 2]>,
    /// How a car is steered, right positive ([`Input::steering`]); none
    /// in an intent that drives no car on the pad, whose car goes by
    /// `movement`.
    pub car_steer: Option<f32>,
    /// The left stick's part of that, for the log ([`crate::bike_log`]).
    pub steer_stick: f32,
    pub sprint: bool,
    pub walk: bool,
    pub jump: bool,
    /// Jump held: the brake when driving, climbing in a helicopter.
    pub hold_jump: bool,
    /// Crouch held.
    pub lower: bool,
    /// Reload held: coming down in a helicopter (the game's own hint,
    /// "[jump] Ascend [reload] Descend", string c926a880).
    pub reload_held: bool,
    /// Get in or out of a vehicle.
    pub use_pressed: bool,
    /// Turn an overturned vehicle back up: the autoplay's only, for no
    /// button of the 360's does it.
    pub right_vehicle: bool,
    /// The horn held, driving: the melee's key, which the game's texts
    /// name `[honk]` as they name it `[bash]` (both the B button,
    /// [`m2_game::gui_runtime::button_glyph`]).
    pub honk: bool,
    /// Camera turn, radians: (yaw, pitch).
    pub look: Vec2,
    /// How far over the look stick is, 0..1, for the aim assist
    /// ([`m2_engine::aim_assist::AimAssist::strength`]).
    pub look_stick: f32,
    /// On the pad in a tank: its camera's eased yaw and pitch inputs and
    /// the pitch stick ([`ChaseDrive::stick`]).
    pub tank_stick: Option<[f32; 3]>,
    /// The pad's A less X, and in a helicopter its right stick across
    /// (right positive; [`crate::drive_controls`]).
    pub pad_pedals: f32,
    pub heli_turn: f32,
    /// Driving: the camera reset (R3, or the binoculars' key) was pressed
    /// ([`ChaseDrive::reset`]), held, and the camera mode pressed.
    pub camera_reset: bool,
    pub look_back: bool,
    pub view_switch: bool,
    /// Weapons.
    pub trigger: Trigger,
}

impl Intent {
    /// The way she walks: [`movement`](Self::movement) no longer than a
    /// full push (a diagonal of the keys is no faster than straight).
    pub fn walking(&self) -> Vec2 {
        self.movement.clamp_length_max(1.0)
    }

    pub fn from_input(input: &mut Input, config: &CameraConfig, mouse_look: bool) -> Self {
        let (dx, dy) = input.take_look(mouse_look);
        let (yaw, pitch) = input.take_pad_turn();
        let invert = if config.invert_y { -1.0 } else { 1.0 };
        // Turning right turns the yaw (from +z towards +x) back.
        let look = Vec2::new(
            -dx as f32 * config.mouse_sensitivity - yaw as f32,
            -dy as f32 * config.mouse_sensitivity * invert + pitch as f32 * invert,
        );
        Self {
            movement: Vec2::new(
                input.axis(Action::MoveLeft, Action::MoveRight),
                input.axis(Action::MoveBack, Action::MoveForward),
            ),
            pedals: Some(input.pedals()),
            car_steer: input.steering(),
            steer_stick: input.car_steer.unwrap_or(0.0),
            sprint: input.held(Action::Sprint),
            walk: input.held(Action::Walk),
            jump: input.take_pressed(Action::MoveUp),
            hold_jump: input.held(Action::MoveUp),
            lower: input.held(Action::MoveDown),
            reload_held: input.held(Action::Reload),
            use_pressed: input.take_pressed(Action::Use),
            right_vehicle: false,
            honk: input.held(Action::Melee),
            look,
            // Invented: the mouse has no stick; moving, it counts as the
            // stick part way over (0.5), still as the stick at rest.
            look_stick: if input.look_stick > 0.0 {
                input.look_stick
            } else if dx != 0.0 || dy != 0.0 {
                0.5
            } else {
                0.0
            },
            // None while the pad rests and the keys or the mouse are used: a
            // mouse has no stick to hold the view by
            // ([`m2_engine::pad_camera::TankView::step`]).
            tank_stick: input
                .tank_stick()
                .filter(|_| input.pad() && dx == 0.0 && dy == 0.0),
            pad_pedals: input.pad_pedals,
            heli_turn: input.heli_turn,
            camera_reset: false,
            look_back: false,
            view_switch: false,
            trigger: Trigger {
                fire: input.held(Action::Fire),
                reload: input.take_pressed(Action::Reload),
                aim: input.held(Action::Aim),
                throw: input.take_pressed(Action::Throw),
                throw_held: input.held(Action::Throw),
                next_explosive: input.take_pressed(Action::Explosive),
                detonate: input.take_pressed(Action::Detonate),
                seat: input.take_pressed(Action::Seat),
                melee: input.take_pressed(Action::Melee),
                select: if input.take_pressed(Action::Rifle) {
                    Some(Weapon::Rifle)
                } else if input.take_pressed(Action::Launcher) {
                    Some(Weapon::Rpg)
                } else {
                    None
                },
                support: input.take_pressed(Action::Support),
                support_down: input.take_pressed(Action::SupportDown),
                pda: input.take_pressed(Action::Pda),
            },
        }
    }
}

/// A melee bash she is in: seconds into it, its clip, and whether it is
/// the low one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bash {
    pub time: f32,
    clip: usize,
    pub low: bool,
    /// Laid over her legs by the row's partitions ([`Moves::bash_layers`]),
    /// else played whole.
    layered: bool,
    /// She may still move: the human state table's action allows it
    /// (its first word `TRUE` or `MOVEONLY`, flag +0x21).
    moves: bool,
}

/// Where she is in a jump.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Leap {
    /// On the ground.
    No,
    /// On the ground in the take-off (`Upright` `JumpTakeoffMoving` or
    /// `JumpTakeoffStationary`): seconds into its clip, the clip, and when
    /// in it its `jump` event launches her.
    Windup(f32, usize, f32),
    /// In the air, this many seconds after taking off.
    Air(f32),
    /// Landed this many seconds ago, playing the landing clip.
    Land(f32, usize),
}
/// How far from the one she subdues she stands, metres. From the 360
/// code: `Subdue_Start` 0x8225BE88 places the taker 1 m clear around the
/// target (`HumanSM_PlaceClearAround` 0x8225C530).
pub const SUBDUE_CLEAR: f32 = 1.0;

/// A grab clip, a hold clip and their layering.
type GrabClips = (usize, usize, std::sync::Arc<m2_engine::partition::Layering>);

/// [`Player::grab_clips`] from her `moves`, holding `class`, aiming or not.
fn grab_clips_of(moves: &Moves, class: u32, aiming: bool) -> Option<GrabClips> {
    let h = moves.of(class)?;
    let crouched = aiming && !h.crouch.is_empty();
    let pick = |k: usize| Some((h.grab[k]?, h.hold[k]?));
    let (grab, hold) = if crouched {
        pick(1).or_else(|| pick(0))
    } else {
        pick(0)
    }?;
    Some((grab, hold, moves.grab_layers.clone()?))
}

/// Whether a grenade `t` seconds into a grab of `grab_len` seconds goes
/// with the button `held` or not ([`Player::grab_step`]): once the grab is
/// over, as soon as the button is up.
pub fn grab_goes(t: f32, grab_len: f32, held: bool) -> bool {
    t >= grab_len && !held
}

/// A driven action under way (the 360's physics mode 1 or 2, started by
/// the animation driver 0x82420A00 when the action's row is `Driven`):
/// her placement when it began (+0x1E4), the clip whose root moves her
/// and how far into it she is, and whether she can still fall (mode 2,
/// `gravity`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Driven {
    pub clip: usize,
    pub hash: u32,
    pub time: f32,
    pub start: Vec3,
    pub facing: f32,
    pub falling: bool,
    /// A blast's stagger, not a clip the carry or the scripts have her play.
    pub stagger: bool,
}

/// The player character.
#[derive(Debug)]
pub struct Player {
    pub character: Character,
    /// Heading she faces, radians clockwise from `+z` seen from above.
    pub facing: f32,
    /// Camera heading and pitch (radians, pitch up from the horizon).
    pub yaw: f32,
    pub pitch: f32,
    /// How far the camera is pulled in from where its rig puts it, toward
    /// the point its clearance sweeps from, metres
    /// ([`m2_engine::camera_clear`]; the 360's +0x4CC).
    camera_pull: f32,
    /// Her camera's near plane, metres ([`m2_engine::camera_clear::near`]).
    camera_near: f32,
    /// A vehicle camera's clearance: its pull and the point it pulls
    /// toward ([`Player::keep_chase_clear`]).
    chase_pull: f32,
    chase_point: Vec3,
    /// The largest frustum width and height at 1 m the camera has had
    /// (the 360's +0x4C4, +0x4C8): [`Self::keep_lens`].
    frustum: (f32, f32),
    /// The game's field of view, degrees, and the screen's shape, as last
    /// told ([`Self::keep_lens`]).
    picture: (f32, f32),
    /// The on-foot camera's offsets as they ease to her stance's
    /// ([`Player::ease_camera`]), heights lowered as she aims; `None`
    /// before the first step.
    cam_rig: Option<m2_engine::pad_camera::Offsets>,
    /// Seconds since the mouse last turned the camera.
    look_still: f32,
    /// A car camera's drift back behind it ([`ChaseRig::car`]).
    car_follow: m2_engine::pad_camera::CarFollow,
    /// A helicopter camera's following of it ([`ChaseRig::heli`]), and
    /// the pitch it adds and the roll it gives the view now.
    heli_follow: m2_engine::pad_camera::HeliFollow,
    /// A tank camera's line-up ([`ChaseRig::tank`]), and whether its
    /// pitch was at or past a limit last update (its eased pitch input
    /// goes to 0, [`crate::pad::Pad`]).
    tank_view: m2_engine::pad_camera::TankView,
    pub tank_pitch_held: bool,
    pub heli_lift: f32,
    pub camera_roll: f32,
    /// A car camera's target height, kept between updates
    /// ([`m2_engine::pad_camera::car_target`]).
    car_target_height: Option<f32>,
    /// In a car: its in-car view is on ([`ChaseDrive::view_switch`]).
    pub car_first_person: bool,
    /// While driving: the point the chase camera turns about, and how far
    /// behind it the camera sits ([`ChaseRig`]).
    pub chase_target: Option<(Vec3, f32)>,
    /// While driving: how far above the camera's line the crosshair sits
    /// ([`ChaseRig::aims_high`]).
    aims_high: bool,
    /// False until there is ground under the spawn point to land on.
    pub landed: bool,
    /// Riding a seat with `bIsRiderVulnerable` (its `SeatParameters` bit
    /// 23) and `bIsPlayerVulnerable` (bit 18), where it is: her body stays
    /// in the physics world while she rides, so a blast finds her there,
    /// and the damage event lets a hit on her through (0x822889F8)
    /// ([`crate::combat`]'s blast harm).
    pub seat_exposed: Option<Vec3>,
    /// The spot she was put down at ([`Player::drop_at`]), to land near
    /// while she is still over it; otherwise (a spawn's x and z alone, or
    /// moved since) she lands on the top of whatever is under her.
    land_from: Option<Vec3>,
    /// Set each tick the world around her is still streaming in: she does
    /// not land until it has been quiet for [`SETTLED`] ticks, so that she
    /// lands on the buildings and not inside one that loads a moment later.
    pub streaming: bool,
    /// Set each tick the layers' models near her are still loading.
    pub models_coming: bool,
    /// Ticks in a row the world has been quiet while she waits to land.
    settled: u8,
    /// Ticks she has waited to land: past [`LAND_WAIT`] she no longer
    /// waits for the layers' models.
    waited: u16,
    /// The floor under her was taken down ([`floor_went`](Self::floor_went)):
    /// she waits for the layers' models even with ground far below.
    floor_gone: bool,
    /// She was put down out of a vehicle she was just in
    /// ([`step_out_at`](Self::step_out_at)): the ground there is in, so
    /// she lands without waiting on the world's streaming.
    ground_known: bool,
    /// Set as she lands after her floor went (taken by the log of what
    /// stands there).
    pub floor_landed: bool,
    pub model: Option<(GpuModel, Rig)>,
    /// On a ladder: where the climb holds her and what she plays
    /// ([`crate::ladders`]).
    pub ladder: Option<LadderPose>,
    /// The ladder pose whose clip she last started (its `step`).
    ladder_step: Option<u32>,
    /// The vehicle she is driving (index into the scene's vehicles).
    pub driving: Option<usize>,
    /// Aimed in: crouched, facing the camera's way with the gun
    /// shouldered.
    pub aiming: bool,
    /// The trigger held with a gun ready in her hands, which raises it
    /// without crouching her, and whether it is up.
    pub firing: bool,
    gun: on_foot::GunUp,
    pub gun_up: bool,
    /// Where the camera may look as she aims in: the aim points (0.875 m
    /// up) of the people in her view with a clear line to them, with
    /// their velocities, which the game gathers each step
    /// ([`Player::auto_look`]).
    pub look_targets: Vec<(u32, Vec3, Vec3)>,
    /// The on-foot camera's aim assist ([`m2_engine::aim_assist`]) and
    /// the held gun's set (its `HumanCameraModifier`'s pick, set by the
    /// game each frame; 0 with none).
    pub aim_assist: m2_engine::aim_assist::AimAssist,
    pub assist_set: usize,
    /// The camera's lock on aiming in: the target's point, and how much
    /// of its pull on yaw and pitch is left ([`Player::auto_look`]).
    look_lock: Option<(Vec3, f32, f32)>,
    /// Whether she was aimed in at the auto-look's last step.
    look_was_aiming: bool,
    /// Her view's pitch limits while something else's hold it (an
    /// emplaced gun's turret camera), radians up positive.
    pub look_limits: Option<[f32; 2]>,
    /// Her lens' share of the field of view (her gun's, aiming:
    /// [`crate::game::Game`]'s `aim_lens`), 1 at rest.
    pub lens: f32,
    /// Looking through her gun's scope: the 360's binocular camera with
    /// the scope's zoom ([`m2_engine::binocular_camera`]).
    pub scope: Option<Binoculars>,
    /// Her rifle, jump, throw and fall clips.
    pub clips: FightClips,
    /// Walking, running and sprinting speeds, m/s.
    pub speeds: [f32; 3],
    /// Her swimming speeds: her template's `SwimWalkSpeed`, `SwimJogSpeed`,
    /// `SwimRunSpeed` and `SwimSprintSpeed` ([`m2_engine::tuning::SWIM_SPEEDS`]);
    /// the first three by pace, all four pick her stroke.
    pub swim_speeds: [f32; 4],
    /// Her template's `CarryWalkSpeed` and `CarryJogSpeed`, m/s: the paces
    /// her carry gaits are picked by ([`m2_engine::blend::carry_gait`]).
    pub carry_paces: [f32; 2],
    /// Her full swimming speed, m/s: the larger of her template's
    /// `SwimRunSpeed` and `SwimSprintSpeed`.
    pub swim_full: f32,
    /// Her template's jump, gravity, turn and paces
    /// ([`Player::set_motion`]).
    pub motion: HumanMotion,
    /// Her turn to face where she goes, and the slide to a stop after a
    /// run ([`on_foot`]).
    turn: Turn,
    run_stop: RunStop,
    /// The way and speed she moves over the ground, m/s
    /// ([`on_foot::pace`], [`on_foot::swing`]).
    ground: Vec2,
    /// The pace the stick picked this step, and her getting going
    /// ([`on_foot::Start`]).
    pace: Pace,
    start: Start,
    /// Seconds since she last stood on something.
    unsupported: f32,
    /// The way she last moved (a unit vector), the way a slide to a stop
    /// carries her.
    way: Vec2,
    /// Seconds left of the hold on her stick after she aims in
    /// ([`on_foot::CROUCH_HOLD`]), and whether she aimed last step.
    crouch_hold: Option<f32>,
    was_aiming: bool,
    /// Aiming on the move: whether her legs walk forwards or backwards
    /// ([`on_foot::AimLegs`]).
    aim_legs: AimLegs,
    /// Standing aimed: a shuffle round under way, and the camera's yaw
    /// last step (how fast the aim turns).
    shuffle: Option<on_foot::Shuffle>,
    /// Her lean into a turn on the run, and her facing last step
    /// ([`m2_engine::blend::RunLean`]).
    lean: m2_engine::blend::RunLean,
    lean_facing: f32,
    last_yaw: f32,
    /// Her body's heading left where her aim was when she stopped aiming
    /// standing, which her feet come round to ([`feet_follow`]).
    body: Option<f32>,
    /// Playing the slide to a stop's clip ([`crate::held::Held::run_stop`]).
    stopping: Option<usize>,
    /// In a jump, until she has landed.
    leap: Leap,
    /// Jump was pressed while she was landing: she jumps again as the
    /// landing ends.
    jump_queued: bool,
    /// The stance and action the state table has her in through a jump
    /// ([`m2_engine::human_state`]), and whether the air's loop plays.
    human: m2_engine::human_state::HumanState,
    air_looped: bool,
    /// The press's message was `JumpMoving` (the stick past three
    /// quarters, [`m2_engine::human_state::jump_message`]): her take-off
    /// is the moving one.
    jump_moving: bool,
    /// In the 360's in-air state since the jump's launch
    /// ([`in_the_air`]): only then does touching down land her.
    left_ground: bool,
    /// Seconds she has touched the ground while in the air's `Leap`: the
    /// landing starts once she has for one 360 step
    /// ([`m2_engine::physics::HOLD_STEP`]).
    touchdown: f32,
    /// The rise's clip and action, waiting for her body's first 360 step
    /// off the ground to be over, and the seconds since the launch
    /// ([`Self::rise_due`]).
    rise: Option<(f32, usize, u32)>,
    /// A stagger picked for her, to start on her rig this step (its clip
    /// and action), and the seconds since her last began
    /// ([`m2_engine::stagger`]).
    stagger_pending: Option<(usize, u32, m2_assets::animation_table::Driven)>,
    since_stagger: Option<f32>,
    /// Whether she carries someone (a subdued prisoner): her gaits are
    /// then the `Carrying` stance's ([`crate::held::Moves::carrying`]; from
    /// the 360 code, the stance's own locomotion node).
    pub carrying: bool,
    /// Seconds into a grenade throw, while she throws.
    pub throwing: Option<f32>,
    /// The throw's clip and when in it the grenade leaves her hand, picked
    /// as it starts ([`Player::start_throw`]).
    throw_clip: Option<(usize, f32)>,
    /// A melee bash, while she bashes: she stands, facing the camera's
    /// way.
    pub bashing: Option<Bash>,
    /// Setting off her C4: the detonate clip and seconds into it, over
    /// her upper body ([`Player::start_detonate`]).
    pub detonating: Option<(usize, f32)>,
    /// A grenade taken in hand to throw: seconds since the grab began
    /// ([`Player::start_grab`]).
    pub grabbing: Option<f32>,
    /// The launcher is up (not the rifle): it rides on her shoulder.
    pub launcher: bool,
    /// Down (out of health, or knocked down): she lies where she fell.
    pub down: bool,
    /// Out of an overturned vehicle at the end of her crawl: to get up
    /// (`Prone` `CrawlExitVehicleGetup`, [`crate::combat::Combat`]).
    pub crawled_out: bool,
    /// Thrown off a vehicle (exit 3, 0x822A1B70): to be knocked down.
    pub tossed: bool,
    /// Put out of a vehicle that died under her (exit 4, 0x822A2178): to
    /// be knocked down for that many seconds, her ragdoll starting with
    /// [`launch`](Self::launch).
    pub knock_for: Option<f32>,
    /// The launch her ragdoll starts with, from the exit message
    /// ([`m2_engine::ragdoll_launch::exit_launch`]).
    pub launch: Option<Vec3>,
    /// The last toss: the vehicle's velocity it carried and the launch
    /// made of it (for `--toss-check`).
    pub last_toss: Option<(Vec3, Vec3)>,
    /// How far she falls, from leaving the ground to coming down
    /// ([`on_foot::FallWatch`]), and a fall that hurt her this step, for
    /// the fight to take from her health.
    fall: on_foot::FallWatch,
    pub fell: Option<on_foot::Fell>,
    /// Sitting in the seat of the vehicle she drives, posed and placed
    /// there (`hijack::Hijacks::seat`): drawn though driving.
    pub seated: bool,
    /// Her limp body, while she is down from a death on foot: the 360's
    /// plain `Die` has no clip and makes a person a ragdoll at once
    /// ([`crate::combat::Combat`] makes it and takes it away).
    pub ragdoll: Option<m2_engine::RagdollId>,
    /// While she lies limp: the 360's camera for it
    /// ([`m2_engine::ragdoll_camera`]) and where it looks from and along.
    pub limp_camera: Option<m2_engine::ragdoll_camera::RagdollCamera>,
    pub limp_view: Option<(Vec3, Vec3)>,
    /// The expressions on her face ([`m2_engine::face_expression`]): she
    /// blinks from the start, as everyone does (0x8241F360), her mouth
    /// flaps while a line of hers plays, and a stagger shows `Angry`.
    pub face: m2_engine::face_expression::Face,
    /// The state of her face's own random numbers.
    face_seed: u64,
    /// Seated: model to world for her body, the vehicle's whole turn
    /// (pitch and roll as well as heading) with her clip's origin on the
    /// seat ([`model_matrix`](Self::model_matrix)).
    pub seat_frame: Option<Mat4>,
    /// On an emplaced gun she mans, seated by its seat's clip
    /// ([`crate::hijack::Hijacks::seat`]).
    pub manning: bool,
    /// Her clips for each class of weapon she can hold, a switch's and
    /// the pickup's ([`crate::held`]).
    pub moves: Moves,
    /// What the fight has in her hands (set each tick), and what her
    /// pose holds: they differ while a switch plays.
    pub in_hand: InHand,
    shown: InHand,
    /// A weapon switch, while it plays over her upper body.
    pub switching: Option<Switch>,
    /// Standing still: the idle, the second idle or the fidget, as the
    /// 360's standing mode times them ([`m2_engine::stand_idle`]), and
    /// the seconds the fidget has played.
    stand: m2_engine::stand_idle::StandIdle,
    fidgeted: f32,
    /// Her binoculars, while they are up ([`crate::binoculars`]): the
    /// frame is seen through them and her body is left out.
    pub binoculars: Option<Binoculars>,
    /// Picking a weapon up: the clip and seconds in (she stands).
    pub picking: Option<(usize, f32)>,
    /// Subduing someone ([`Player::start_subdue`]): her `Upright`
    /// `SubdueAttacker` clip and seconds in (she stands).
    pub subduing: Option<(usize, f32)>,
    /// A driven action under way: its clip's root moves her
    /// ([`Driven`]).
    pub driven: Option<Driven>,
    /// Changing the clip ([`Player::start_reload`]): the clip and seconds
    /// in, over her upper body.
    pub reloading: Option<(usize, f32)>,
    /// The scripts put her weapons away (`Human.DisableWeapons`): none is
    /// drawn or fired until `EnableWeapons`.
    pub holstered: bool,
    /// In the water, out of her depth: she swims ([`Swim`]).
    pub swim: Option<Swim>,
    /// Under the sea's level where there is no water
    /// ([`Physics::sea_at`]): logged once as she goes under it.
    dry_below_sea: bool,
}

/// Swimming: how long she has been in, for the stroke's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swim {
    pub since: f32,
    /// Her standing capsule's height, for when she stands again.
    pub stand: f32,
}

/// The class whose stance and gaits she takes holding `class`. The
/// launchers keep the rifle's: the weapons' grip and the aim's turn are
/// worked out on the rifle's aim, and with the rocket class's own (round
/// 13) the RPG lay across her chest.
fn posed_class(class: u32) -> u32 {
    if class == m2_assets::name_hash("rocket") {
        m2_assets::animation_table::RIFLE
    } else {
        class
    }
}

/// Whether a jump `t` seconds after its launch has reached the 360's
/// in-air state, the one touching down ends. From the 360 code: the
/// jumping state (its step 0x82691CA8) sets the jump's velocity on its
/// first step and goes to the in-air state on its second, whether or not
/// the ground still holds her; the in-air state hands back to the ground as
/// soon as it does (0x8268DAE0). Off the ground sooner, she is in it.
fn in_the_air(grounded: bool, t: f32) -> bool {
    !grounded || t >= m2_engine::physics::HOLD_STEP - 1e-4
}

impl Player {
    /// Whether she swims.
    pub fn swimming(&self) -> bool {
        self.swim.is_some()
    }

    /// How she stands still: the idle, the second idle or the fidget.
    pub fn standing(&self) -> m2_engine::stand_idle::Standing {
        self.stand.state
    }

    /// Whether her weapons are away: swimming, or put away by the scripts
    /// ([`holstered`](Self::holstered)). None is drawn in her hands or on
    /// her back, and nothing fires.
    pub fn weapons_away(&self) -> bool {
        self.swimming() || self.holstered
    }

    /// Logs, once as she goes under it, a place below the sea's level that
    /// has no `water` over it, with what says so (an underpass, #1751).
    fn note_dry_below_sea(&mut self, physics: &Physics, at: Vec3, water: Option<f32>) {
        let under = physics.water().map_or(0.0, |sea| sea - at.y);
        if water.is_some() || under <= 0.0 {
            self.dry_below_sea = false;
        } else if under > 1.0 && !self.dry_below_sea {
            self.dry_below_sea = true;
            eprintln!(
                "water: none at {at:.1}, {under:.1} m under the sea's level: {}",
                physics.water_reason(at.x, at.z)
            );
        }
    }

    /// Whether water deep enough may take her now: on her feet or in the
    /// air, not in a take-off or a landing.
    ///
    /// From the 360 code: the in-air state (0x82171270) makes the ground
    /// state's depth test and goes to swimming too. A velocity set outright
    /// (a ditch, +0x250) is held one step without the state machine
    /// (0x8217A2D0), and a jump reaches the in-air state only after its
    /// jumping one ([`in_the_air`]), so neither swims at once. The in-air
    /// state does nothing while the byte at the person's +0x234 is set,
    /// which 0x8217C4A8 copies each step from her grapple's +4: on while
    /// its rope exists (0x82174238), off as it lets go (0x82172990). Not
    /// ported: reeled in low over deep water she may start to swim here,
    /// while the port's line goes on placing her ([`crate::grapple`]).
    ///
    /// Not as in the 360: its ground state makes the test through a
    /// take-off and a landing too (they are the animation's, not Havok's).
    fn water_takes(&self) -> bool {
        match self.leap {
            Leap::No => true,
            Leap::Air(_) => self.left_ground && self.character.hold <= 0.0,
            Leap::Windup(..) | Leap::Land(..) => false,
        }
    }

    /// Swims her when the water under her is out of her depth
    /// ([`SWIM_START`]), `direction` the way she is told to go: she floats
    /// at the surface, drawn there ([`Player::model_matrix`]), goes at her swimming speed for her pace ([`Player::swim_speeds`]) and plays
    /// the stroke, her weapon away. Where the ground lifts her out again
    /// (its rule at [`SWIM_START`]) she stands up with the climb-out. True while she
    /// swims: the rest of the step (running, jumping, aiming) is left
    /// out.
    ///
    /// From samples (the on-foot tables): the `Swim` stance's `EnterSwim`
    /// handle (cca02d6b) gives the looped stroke c846e6fd, which the
    /// transition table enters from any handle; `Upright` `ExitSwim`
    /// (e5653a8b) gives the climb-out 97c840ed. From the 360 code: the
    /// depths and speeds ([`SWIM_START`]), and the stroke picked and
    /// played as a gait is ([`crate::npc::FightClips::swim_clip`]). The
    /// water is the sea or,
    /// higher, the game's water heights there (rivers, pools, lakes:
    /// [`Physics::water_at`]).
    fn update_swim(&mut self, physics: &Physics, direction: Vec3, speed: f32, dt: f32) -> bool {
        let at = self.character.position;
        let water = physics.water_at(at.x, at.z);
        self.note_dry_below_sea(physics, at, water);
        let Some(water) = water else {
            // Swum past the water's edge: back to her standing shape.
            if let Some(s) = self.swim.take() {
                eprintln!(
                    "player: out of the water at {at:.1}: {}",
                    physics.water_reason(at.x, at.z)
                );
                self.character.height = s.stand;
            }
            return false;
        };
        let top = at.y.max(water) + 1.0;
        let ground = physics
            .cast_ray(at.with_y(top), Vec3::NEG_Y, 400.0)
            .map(|(d, _)| top - d);
        let depth = ground.map_or(f32::INFINITY, |g| water - g);
        match self.swim {
            // From the 360 code: in when the water is half her standing
            // capsule over her feet, on the ground (0x82171330) and in the
            // air (0x82171270) alike, where the water may take her
            // ([`water_takes`](Self::water_takes)).
            None if on_foot::swim::enters_water(at.y, self.character.height, water)
                && self.water_takes() =>
            {
                eprintln!("player: out of her depth ({depth:.1} m) at {at:.1}: she swims");
                eprintln!(
                    "water: at {at:.1} decided by {}",
                    physics.water_reason(at.x, at.z)
                );
                // The swim shape: a ball of her radius from her position up
                // to 2r + 0.1 (shape 3, 0x82177340).
                let stand = self.character.height;
                self.character.height = 2.0 * self.character.radius + 0.1;
                self.swim = Some(Swim { since: 0.0, stand });
                self.aiming = false;
                self.throwing = None;
                self.bashing = None;
                self.detonating = None;
                self.grabbing = None;
                self.picking = None;
                self.subduing = None;
                // Whatever she was doing ends, out of the air or from the
                // ground alike: her action, which may hold her still, and
                // a jump's rise. Inferred: the tables have a `Swim` stance
                // entered from any handle (the samples above); the 360's
                // change of state there is not traced (0x8217C4A8 sets only
                // that she swims). Invented: `Upright` `Idle` stands in
                // for that stance, which the port does not keep.
                self.leap = Leap::No;
                self.human = m2_engine::human_state::HumanState::default();
                self.rise = None;
            }
            // Out when the ground holds the swim shape more than its
            // radius above the water (0x821715F8), and only where her
            // standing capsule fits: 0x82178110 tries it first (0x8217C870)
            // and leaves her swimming when it doesn't.
            Some(s)
                if on_foot::swim::leaves_water(
                    self.character.grounded,
                    at.y,
                    self.character.radius,
                    water,
                ) && physics.room_to_stand(&self.character, s.stand) =>
            {
                eprintln!("player: in her depth ({depth:.1} m) at {at:.1}: she stands");
                self.character.height = s.stand;
                self.swim = None;
                if let Some(g) = ground {
                    self.character.position.y = self.character.position.y.max(g);
                }
                if let (Some((_, rig)), Some(clip)) = (&mut self.model, self.clips.swim_out) {
                    rig.animator.play_once(clip);
                    self.leap = Leap::Land(0.0, clip);
                }
                return false;
            }
            _ => {}
        }
        let Some(swim) = &mut self.swim else {
            return false;
        };
        swim.since += dt;
        // From the 360 code (0x821715F8): each step her velocity goes half
        // way to the stick's way times her full swimming speed, the larger
        // of her `SwimRunSpeed` and `SwimSprintSpeed` (0x82177830).
        // Up or down, half way each step to the speed that would close the
        // gap to the water at that speed (clamped to it): she floats with
        // her position, the swim shape's bottom, at the surface.
        let _ = speed;
        let next = on_foot::swim::swim_velocity(
            self.character.velocity,
            Vec2::new(direction.x, direction.z),
            self.swim_full,
            at.y,
            water,
        );
        let wanted = next.with_y(0.0);
        // move_character takes gravity off what it is given.
        let v = next.y + self.character.gravity * dt;
        self.character.velocity.y = v;
        physics.move_character(&mut self.character, wanted, Some(v), dt);
        // She turns as on the ground (0x8217BB60 in every state but
        // Havok's in-air one): her template's `MaxRotationSpeed`, built
        // up at the turn's usual rate.
        if direction.length_squared() > 0.01 {
            let target = direction.x.atan2(direction.z);
            let max = on_foot::swim::swim_turn_max(self.motion.max_rotation);
            self.facing = self
                .turn
                .step(self.facing, target, on_foot::TURN_ACCEL, max, dt);
        } else {
            self.turn = Turn::default();
        }
        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        if let Some((_, rig)) = &mut self.model {
            rig.animator.set_upper(None);
            rig.animator.stance(m2_engine::blend::stance::SWIM);
            rig.two_handed = false;
            let rate = match self.clips.swim_clip(rig, self.swim_speeds, moved, 0) {
                Some((clip, rate)) => {
                    if rig.animator.current().map(|c| c.0) != Some(clip) {
                        eprintln!(
                            "player: swims with clip {:08x} at {rate:.2}x ({moved:.1} m/s)",
                            rig.clips[clip].hash
                        );
                    }
                    rig.animator.play(clip);
                    rate
                }
                None => 1.0,
            };
            rig.advance_at(dt, rate);
        }
        true
    }

    /// A player who will drop onto the ground at `(x, z)` once it loads.
    pub fn new(x: f32, z: f32, yaw: f32, model: Option<(GpuModel, Rig)>) -> Self {
        Self {
            character: Character {
                gravity: JENNIFER.gravity,
                ..Character::new(Vec3::new(x, 0.0, z))
            },
            facing: yaw,
            yaw,
            pitch: -0.2,
            camera_pull: 0.0,
            camera_near: m2_engine::projection::NEAR,
            chase_pull: 0.0,
            chase_point: Vec3::ZERO,
            frustum: (0.0, 0.0),
            picture: (m2_engine::projection::FOV.to_degrees(), 16.0 / 9.0),
            cam_rig: None,
            chase_target: None,
            aims_high: false,
            look_still: 0.0,
            car_follow: Default::default(),
            heli_follow: Default::default(),
            tank_view: Default::default(),
            tank_pitch_held: false,
            heli_lift: 0.0,
            camera_roll: 0.0,
            car_target_height: None,
            car_first_person: false,
            landed: false,
            seat_exposed: None,
            land_from: None,
            streaming: false,
            settled: 0,
            waited: 0,
            floor_gone: false,
            ground_known: false,
            floor_landed: false,
            models_coming: false,
            model,
            ladder: None,
            ladder_step: None,
            driving: None,
            aiming: false,
            firing: false,
            gun: Default::default(),
            gun_up: false,
            look_targets: Vec::new(),
            aim_assist: Default::default(),
            assist_set: 0,
            look_lock: None,
            look_was_aiming: false,
            look_limits: None,
            lens: 1.0,
            scope: None,
            clips: FightClips::default(),
            speeds: SPEEDS,
            swim_speeds: SWIM_SPEEDS,
            swim_full: on_foot::swim::swim_full(SWIM_SPEEDS[2], SWIM_SPEEDS[3]),
            carry_paces: CARRY_PACES,
            motion: JENNIFER,
            turn: Turn::default(),
            run_stop: RunStop::default(),
            ground: Vec2::ZERO,
            pace: Pace::Still,
            start: Start::default(),
            unsupported: 0.0,
            way: Vec2::Y,
            stopping: None,
            crouch_hold: None,
            was_aiming: false,
            aim_legs: AimLegs::Still,
            shuffle: None,
            lean: Default::default(),
            lean_facing: yaw,
            last_yaw: yaw,
            body: None,
            leap: Leap::No,
            jump_queued: false,
            human: m2_engine::human_state::HumanState::default(),
            air_looped: false,
            rise: None,
            jump_moving: false,
            left_ground: false,
            touchdown: 0.0,
            stagger_pending: None,
            since_stagger: None,
            carrying: false,
            throwing: None,
            throw_clip: None,
            bashing: None,
            detonating: None,
            grabbing: None,
            launcher: false,
            down: false,
            crawled_out: false,
            tossed: false,
            knock_for: None,
            launch: None,
            last_toss: None,
            fall: on_foot::FallWatch::default(),
            fell: None,
            seated: false,
            ragdoll: None,
            limp_camera: None,
            limp_view: None,
            face: {
                let mut face = m2_engine::face_expression::Face::default();
                face.play(
                    m2_engine::face_expression::BLINK,
                    1.0,
                    -1.0,
                    [0.3, 0.7, 0.5, 0.1],
                );
                face
            },
            face_seed: 0x2545_f491_4f6c_dd1d,
            seat_frame: None,
            manning: false,
            moves: Moves::default(),
            in_hand: InHand::default(),
            shown: InHand::default(),
            switching: None,
            stand: m2_engine::stand_idle::StandIdle::new(0.5),
            fidgeted: 0.0,
            picking: None,
            subduing: None,
            driven: None,
            reloading: None,
            binoculars: None,
            swim: None,
            dry_below_sea: false,
            holstered: false,
        }
    }

    /// Takes her template's `_HumanPhysics` tuning: her jump, the gravity
    /// she falls under and how fast she turns.
    pub fn set_motion(&mut self, motion: HumanMotion) {
        self.motion = motion;
        self.character.gravity = motion.gravity;
        self.character.strength = motion.strength;
        self.character.mass = motion.mass;
        // Her template's standing capsule, feet to the full height.
        self.character.radius = motion.capsule_radius;
        self.character.height = motion.capsule_height.max(2.0 * motion.capsule_radius);
    }

    /// The speeds of a hero whose template gives `theirs` (walk, run,
    /// sprint) where Jennifer's gives `hers`: hers scaled by each ratio.
    pub fn hero_speeds(theirs: [f32; 3], hers: [f32; 3]) -> [f32; 3] {
        let mut out = SPEEDS;
        for ((o, t), h) in out.iter_mut().zip(theirs).zip(hers) {
            if h > 0.0 {
                *o *= t / h;
            }
        }
        out
    }

    /// Takes `model` as her body, with its rig's fight `clips`: a jump,
    /// throw or bash under way played the old rig's clips by index, so it
    /// stops.
    pub fn set_body(&mut self, model: Option<(GpuModel, Rig)>, clips: FightClips, moves: Moves) {
        self.model = model;
        self.clips = clips;
        self.moves = moves;
        self.leap = Leap::No;
        self.jump_queued = false;
        self.throwing = None;
        self.bashing = None;
        self.detonating = None;
        self.grabbing = None;
        self.switching = None;
        self.picking = None;
        self.subduing = None;
        self.reloading = None;
        // The rifle's clips are the ones just given: another class held
        // takes its own.
        self.shown = InHand::default();
        let now = self.in_hand;
        self.hold_class(now);
    }

    /// Her pose holds `held` from now: its class's fight clips and gaits
    /// ([`Moves::of`]).
    fn hold_class(&mut self, held: InHand) {
        self.shown = held;
        if let Some((_, rig)) = &mut self.model {
            rig.barrel = ![
                m2_assets::name_hash("pistol"),
                m2_assets::animation_table::UNARMED,
            ]
            .contains(&held.class);
        }
        let Some(set) = self.moves.of(posed_class(held.class)) else {
            return;
        };
        self.clips = set.clips;
        if let Some((_, rig)) = &mut self.model {
            rig.set_sweeps(set.sweeps);
        }
        if let Some((_, rig)) = &mut self.model
            && let Some(l) = rig.locomotion.as_mut()
        {
            l.clips.extend(set.gaits.iter().copied());
            let gait = rig.gait;
            rig.set_gait(gait);
        }
    }

    /// Starts picking a weapon up off the ground (the whole body, once:
    /// she stands till it is over), if she has the clip and is free to.
    /// Starts driven action clip `clip` (its row `Driven` `true`, or
    /// `gravity` with `falling`): her controls held while it plays, its
    /// root moving her ([`Driven`]). False with no model or the clip.
    pub fn start_driven(&mut self, clip: Option<usize>, falling: bool) -> bool {
        let Some(clip) = clip else {
            return false;
        };
        let Some((_, rig)) = self.model.as_mut() else {
            return false;
        };
        let Some(c) = rig.clips.get(clip) else {
            return false;
        };
        let hash = c.hash;
        rig.animator.set_upper(None);
        rig.animator
            .replay_action(clip, m2_engine::blend::action::UNNAMED);
        rig.two_handed = false;
        eprintln!(
            "driven: {hash:08x} starts ({:.2} s){}",
            c.info.duration,
            if falling { ", falling" } else { "" }
        );
        self.driven = Some(Driven {
            clip,
            hash,
            time: 0.0,
            start: self.character.position,
            facing: self.facing,
            falling,
            stagger: false,
        });
        true
    }

    /// One step of the driven action under way, its clip's root having
    /// moved `motion.0` (her own space) of its `motion.1` seconds: the
    /// clip's root moves her toward where it has taken her since its
    /// start, at most 30 m/s, the proxy as ever stopping her at walls
    /// (`HumanPhys_DrivenVelocity` 0x82179F40), no walk and no gravity
    /// but the `gravity` rows' (0x8217A2D0's driven modes). Ends the action
    /// once its clip has played.
    pub fn step_driven(&mut self, physics: &Physics, motion: (Vec3, f32), dt: f32) {
        let Some(d) = self.driven else {
            return;
        };
        // Across only: the pose she is drawn with keeps the clip's height
        // (its root pinned only across), so moving her body up and down as
        // well would count it twice (inferred).
        let world = (Quat::from_rotation_y(d.facing) * motion.0).with_y(0.0);
        let v = m2_engine::on_foot::driven_velocity(
            d.start,
            world,
            self.character.position,
            dt,
            d.falling,
            self.character.velocity.y,
            self.character.gravity,
        );
        self.character.velocity = v;
        self.character.hold = dt;
        physics.move_character(&mut self.character, Vec3::ZERO, None, dt);
        // A stagger can carry her over an edge. Her time off the ground
        // runs on through it, so she is falling as it ends and may not
        // fire ([`Self::lets_fire`]). From samples: `StaggerLong` leads on
        // `Falling` to `InAir` `Fall`, neither of which allows weapons.
        if d.stagger {
            self.unsupported = if self.character.grounded {
                0.0
            } else {
                self.unsupported + dt
            };
        }
        if d.time >= motion.1 {
            let moved = (self.character.position - d.start).with_y(0.0).length();
            eprintln!(
                "driven: {:08x} ended, {moved:.2} m from its start ({:.2} m by its clip)",
                d.hash,
                world.length()
            );
            self.character.velocity = Vec3::ZERO;
            self.driven = None;
        }
    }

    pub fn start_pickup(&mut self) -> bool {
        let Some(clip) = self.moves.pickup else {
            return false;
        };
        if !self.can_bash() || self.picking.is_some() || self.driving.is_some() {
            return false;
        }
        let Some((_, rig)) = self.model.as_mut() else {
            return false;
        };
        rig.animator.set_upper(None);
        rig.animator
            .replay_action(clip, m2_engine::blend::action::UNNAMED);
        rig.two_handed = false;
        eprintln!("anim: pickup {:08x}", rig.clips[clip].hash);
        self.picking = Some((clip, 0.0));
        true
    }

    /// Starts subduing someone lying at `target`, as the 360's
    /// `Subdue_Start` (0x8225BE88) does the taker's side: she turns to
    /// face them (`HumanSM_FaceToward` 0x8225BD58), stands clear of them
    /// at [`SUBDUE_CLEAR`] (`HumanSM_PlaceClearAround` 0x8225C530), and
    /// plays her `Upright` `SubdueAttacker` clip whole. The seconds it
    /// lasts, which the subdue lasts (`Subdue_Finish` 0x8225C070 runs as
    /// it ends); `None` without the clip. Not while she carries someone.
    pub fn start_subdue(&mut self, target: Vec3) -> Option<f32> {
        if self.carrying || self.driving.is_some() {
            return None;
        }
        let away = (self.character.position - target) * Vec3::new(1.0, 0.0, 1.0);
        let away = away
            .try_normalize()
            .unwrap_or_else(|| -Vec3::new(self.facing.sin(), 0.0, self.facing.cos()));
        let at = target + away * SUBDUE_CLEAR;
        self.character.position.x = at.x;
        self.character.position.z = at.z;
        self.facing = (-away.x).atan2(-away.z);
        let clip = self.clips.subdue?;
        let (_, rig) = self.model.as_mut()?;
        rig.animator.set_upper(None);
        rig.animator
            .replay_action(clip, m2_engine::blend::action::UNNAMED);
        rig.two_handed = false;
        let length = rig.clips[clip].info.duration;
        self.subduing = Some((clip, 0.0));
        Some(length)
    }

    /// Leaves what she does on foot behind for a vehicle's clips (in a
    /// seat, or hijacking one), which only [`update`](Self::update)
    /// would otherwise end: the weapon's pose over her upper body (a
    /// carried rifle's arm, an aim, a throw), her aim's turn, a bash and
    /// a jump. Back on foot, `update` takes them up again.
    pub fn off_foot(&mut self) {
        self.ground = Vec2::ZERO;
        self.start = Start::default();
        self.run_stop = RunStop::default();
        self.stopping = None;
        self.crouch_hold = None;
        self.turn = Turn::default();
        self.leap = Leap::No;
        self.jump_queued = false;
        self.throwing = None;
        self.bashing = None;
        self.detonating = None;
        self.grabbing = None;
        self.picking = None;
        self.subduing = None;
        self.reloading = None;
        self.firing = false;
        self.gun = Default::default();
        self.gun_up = false;
        // A switch under way is over: she holds what the fight has up.
        if self.switching.take().is_some() {
            let now = self.in_hand;
            self.hold_class(now);
        }
        if let Some((_, rig)) = &mut self.model {
            rig.animator.set_upper(None);
            rig.aim = None;
            rig.two_handed = false;
        }
    }

    /// Starts throwing a grenade, if she has a throw to play and isn't
    /// throwing already: the seconds until it leaves her hand. `None`
    /// without the clip (the grenade goes at once).
    ///
    /// From the 360 code ([`m2_engine::hero_action`]): the throw is
    /// `ThrowGrenadeRun` on the move and `ThrowGrenadeIdle` standing, to
    /// the front, back, left or right by the angle from the way she faces
    /// to the way she throws (the camera's), and the tables give the clip
    /// for what she holds ([`crate::held::Held::throws`]). On the move is
    /// her gait above a walk (inferred: the program tests its pace bits
    /// above 1, whose values were not traced). Where the tables give her
    /// none, the throw found by name plays as before.
    pub fn start_throw(&mut self) -> Option<f32> {
        if self.throwing.is_some() {
            return None;
        }
        let (_, rig) = self.model.as_ref()?;
        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        let moving = !matches!(
            crate::scene::loco_gait(self.motion.paces, moved),
            Gait::Idle | Gait::Walk
        );
        let way = m2_engine::hero_action::throw_way(self.facing - self.yaw);
        let tabled = self
            .moves
            .of(self.shown.class)
            .and_then(|h| h.throws.get(&(moving, way)).copied());
        let (clip, release) = tabled.or(self.clips.throw)?;
        eprintln!(
            "anim: throw {:08x} ({}, {}{})",
            rig.clips[clip].hash,
            m2_engine::hero_action::throw_action(moving),
            way.name(),
            if tabled.is_some() { "" } else { "; by name" }
        );
        self.throw_clip = Some((clip, release));
        self.throwing = Some(0.0);
        Some(release)
    }

    /// The grab and hold clips for what she holds, and their layering.
    ///
    /// Aimed in she is `Crouched` (as her crouched clips have it): its
    /// rows' clips, where she has them (from samples: `Crouched`
    /// `GrabGrenade` and `HoldGrenade` lay `UpperBody` over 0x7467CD6E,
    /// as `Upright`'s do).
    fn grab_clips(&self) -> Option<(usize, usize, std::sync::Arc<m2_engine::partition::Layering>)> {
        let h = self.moves.of(self.shown.class)?;
        let crouched = self.aiming && !h.crouch.is_empty();
        let pick = |k: usize| Some((h.grab[k]?, h.hold[k]?));
        let (grab, hold) = if crouched {
            pick(1).or_else(|| pick(0))
        } else {
            pick(0)
        }?;
        Some((grab, hold, self.moves.grab_layers.clone()?))
    }

    /// Takes a grenade in hand as the throw button goes down: the grab
    /// plays over her upper body, then the hold, looped, while the button
    /// stays down ([`Player::grab_step`]). `false` without the clips, or
    /// while she throws, bashes or already holds one (the throw then goes
    /// at the press, as before).
    ///
    /// From the 360 code: a new press of the grenade button starts the
    /// weapon's fire (`Player_OnFootUse` 0x824333E0), which for a thrown
    /// weapon posts `GrabGrenade` (`Weapon_StartFire` 0x82283070).
    pub fn start_grab(&mut self) -> bool {
        if self.throwing.is_some()
            || self.bashing.is_some()
            || self.grabbing.is_some()
            || self.grab_clips().is_none()
        {
            return false;
        }
        self.grabbing = Some(0.0);
        true
    }

    /// Whether the grenade in hand goes now: the grab is over and the
    /// button (`held`) is up. Clears the grab when it does, or when the
    /// grab was cut short (`None` then: nothing in hand).
    ///
    /// From the 360 code: letting go of the button stops the fire
    /// (`Weapon_StopFire` 0x822832F8), which throws at once when the hold
    /// has begun (the hold sets the weapon's +0x2C bit 0x40,
    /// `WeaponUser_OnState` 0x82280FF8); let go during the grab, the
    /// throw starts as the grab ends. The throw's way and speed are taken
    /// from her aim as the button comes up (`Throw_Velocity` 0x82432A78).
    pub fn grab_step(&mut self, held: bool) -> Option<bool> {
        let t = self.grabbing?;
        let (grab, _, _) = self.grab_clips()?;
        let (_, rig) = self.model.as_ref()?;
        if grab_goes(t, rig.clips.get(grab)?.info.duration, held) {
            self.grabbing = None;
            return Some(true);
        }
        Some(false)
    }

    /// Plays her setting off her C4 over her upper body: the detonate
    /// action's clip for what she holds ([`crate::held::Held::detonate`]),
    /// laid on by its row's partitions (`UpperBody` over 0x7467CD6E,
    /// [`crate::held::Moves::detonate_layers`]). `false` without either,
    /// or while she throws or bashes.
    ///
    /// From the 360 code: pressing fire with the detonator (a weapon of
    /// kind 2) posts the detonate action to her (`Player_WeaponButtons`
    /// 0x824367E0); the charges go off at the clip's `fireweapon` event
    /// ([`crate::combat`]).
    pub fn start_detonate(&mut self) -> bool {
        if self.throwing.is_some() || self.bashing.is_some() || self.moves.detonate_layers.is_none()
        {
            return false;
        }
        let Some(clip) = self.moves.of(self.shown.class).and_then(|h| h.detonate) else {
            return false;
        };
        if let Some(c) = self.model.as_ref().and_then(|(_, r)| r.clips.get(clip)) {
            eprintln!("anim: detonate {:08x}", c.hash);
        }
        self.detonating = Some((clip, 0.0));
        true
    }

    /// Starts changing the clip of what she holds: `ReloadRun` on the
    /// move, else `ReloadIdle`, in her stance, the gun's own (`name`, its
    /// name in the clip tables) or its class's ([`crate::held`]), over her
    /// upper body. The clip's seconds, or `None` without one or without
    /// her body (nothing plays).
    pub fn start_reload(&mut self, name: Option<u32>) -> Option<f32> {
        let running = self.character.velocity.with_y(0.0).length() > SET_OFF;
        let held = self.moves.of(self.shown.class)?;
        let clip = held.reload_clip(name, self.aiming, running)?;
        let (_, rig) = self.model.as_ref()?;
        let length = rig.clips.get(clip)?.info.duration;
        eprintln!(
            "anim: reload {:08x} ({length:.2} s{})",
            rig.clips[clip].hash,
            if running { ", running" } else { "" }
        );
        self.reloading = Some((clip, 0.0));
        Some(length)
    }

    /// The names of her clips' events posted since last asked, for the
    /// weapon and melee handlers.
    pub fn take_events(&mut self) -> Vec<String> {
        self.model
            .as_mut()
            .map(|(_, rig)| std::mem::take(&mut rig.posted))
            .unwrap_or_default()
    }

    /// Whether she is in a jump: its take-off, the air or its landing.
    pub fn in_jump(&self) -> bool {
        self.leap != Leap::No
    }

    /// Whether the action she is in lets her weapons fire: not a jump, a
    /// fall or a landing. The one place it is decided; [`crate::combat`]
    /// asks it once a step.
    ///
    /// From samples (the 360's own human state table): the third word is
    /// `FALSE` in `JumpTakeoffMoving`, `JumpTakeoffStationary`, `Jump`,
    /// `JumpLandMoving`, `JumpLandStationary`, `FallImpactLight` and
    /// `FallImpactHeavy` (`Upright`), and in `Jump` and `Fall` (`InAir`),
    /// as in the staggers. The two that do not move her play here as a
    /// landing does; the long one a blast gives is
    /// [`staggers_long`](Self::staggers_long)'s, which holds all her
    /// weapons. It is `TRUE` in `ExitSwim`, which plays as a landing too.
    /// What reads it is [`crate::combat::Trigger`]'s.
    ///
    /// Off a ledge the 360 is in `Fall` once her fall is faster than a
    /// speed of the program's (0x820F9624, not read; 0x8217C4A8). Here it
    /// is once she has been off the ground for the ledge's grace
    /// ([`on_foot::LEDGE_GRACE`]; invented for this), so a step or a bump
    /// does not break her fire. In a seat or in the water it is always
    /// `true`: other handlers fire there, and what she may do in the water
    /// is [`weapons_away`](Self::weapons_away)'s.
    pub fn lets_fire(&self) -> bool {
        if self.driving.is_some() || self.seated || self.swimming() {
            return true;
        }
        match self.leap {
            Leap::No => self.character.grounded || self.unsupported < on_foot::LEDGE_GRACE,
            Leap::Land(_, clip) => Some(clip) == self.clips.swim_out,
            Leap::Windup(..) | Leap::Air(_) => false,
        }
    }

    /// Whether she is free to bash: not throwing, bashing or in a jump.
    pub fn can_bash(&self) -> bool {
        self.throwing.is_none() && self.bashing.is_none() && self.leap == Leap::No
    }

    /// Starts a melee bash (`low`: at something on the ground): the
    /// seconds until the blow lands. `None` without the clip (it lands at
    /// once).
    pub fn start_bash(&mut self, low: bool) -> Option<f32> {
        let (clip, hit) = if low {
            self.clips.bash_low.or(self.clips.bash)
        } else {
            self.clips.bash
        }?;
        let (_, rig) = self.model.as_mut()?;
        // The 360's `Upright` `MeleeBash` row lays the bash on the upper
        // body over the locomotion (`UpperBody` over `LowerBody`); played
        // over her legs each tick ([`Player::step`]'s upper-body clips).
        // The low bash's row is whole-body (no `MeleeBashLow` row lays it
        // over the legs).
        let layered = !low && self.moves.bash_layers.is_some();
        // From the 360 code: a person's wanted move is cleared after each
        // control message unless the action's flag +0x21 is set
        // (`HumanPhys_OnMessage` 0x82178630). From samples: `Upright`
        // `MeleeBash` sets it, `MeleeBashLow` does not.
        let moves = self.moves.states.as_deref().is_some_and(|t| {
            let action = if low { "MeleeBashLow" } else { "MeleeBash" };
            t.stance("Upright")
                .and_then(|s| s.action(action))
                .is_some_and(|a| a.flag_0x21)
        });
        if !layered {
            rig.animator.set_upper(None);
            // From its start, even when it was the last thing played.
            rig.animator
                .replay_action(clip, m2_engine::blend::action::UNNAMED);
        }
        rig.two_handed = false;
        self.bashing = Some(Bash {
            time: 0.0,
            clip,
            low,
            layered,
            moves,
        });
        Some(hit)
    }

    /// Puts her at `at` (getting out of a vehicle, moved by the scripts),
    /// to land on what is under it once the world there has loaded: the
    /// floor or ground nearest under the spot, not the top of whatever
    /// stands over it.
    /// Where her landing stands, for a check that waits on it: landed,
    /// settled ticks, ticks waited, the world still streaming, models
    /// still coming, the spot she was put at, where she is, swimming, on a
    /// ladder, down, driving.
    pub fn landing_state(&self) -> String {
        format!(
            "landed {}, settled {}, waited {}, streaming {}, models coming {}, ground known {}, put at {:?}, at {:.2?}, swimming {}, ladder {}, down {}, driving {:?}",
            self.landed,
            self.settled,
            self.waited,
            self.streaming,
            self.models_coming,
            self.ground_known,
            self.land_from.map(|v| v.to_array()),
            self.character.position.to_array(),
            self.swimming(),
            self.ladder.is_some(),
            self.down,
            self.driving
        )
    }

    /// Off her feet in a jump, a fall out of its take-off or a launch: not
    /// the take-off, nor the landing. For `--air-swim-check`.
    pub fn airborne(&self) -> bool {
        matches!(self.leap, Leap::Air(_))
    }

    /// In a jump or a fall, its landing included.
    pub fn leaping(&self) -> bool {
        self.leap != Leap::No
    }

    /// Put in the water at `at`, swimming: where a check starts her
    /// ([`crate::low_roof_check`]).
    pub fn swim_at(&mut self, at: Vec3) {
        self.character.position = at;
        self.character.velocity = Vec3::ZERO;
        let stand = self.swim.map_or(self.character.height, |s| s.stand);
        self.character.height = 2.0 * self.character.radius + 0.1;
        self.swim = Some(Swim { since: 0.0, stand });
        self.leap = Leap::No;
    }

    pub fn drop_at(&mut self, at: Vec3) {
        self.character.position = at;
        self.character.velocity = Vec3::ZERO;
        self.ground = Vec2::ZERO;
        self.run_stop = RunStop::default();
        self.landed = false;
        self.land_from = Some(at);
        self.waited = 0;
        self.floor_gone = false;
        self.ground_known = false;
    }

    /// [`drop_at`](Self::drop_at) with nothing kept of what she was doing
    /// on foot, in the water or in the air: where a check starts a part
    /// ([`crate::air_swim_check`]). `drop_at` alone keeps a swim, and she
    /// does nothing about it until she has landed.
    pub fn afresh_at(&mut self, at: Vec3) {
        self.out_of_the_vehicle();
        self.drop_at(at);
        self.leap = Leap::No;
        self.left_ground = false;
        self.character.hold = 0.0;
        self.jump_queued = false;
        self.rise = None;
        self.human = m2_engine::human_state::HumanState::default();
        self.fall = on_foot::FallWatch::default();
        self.fell = None;
    }

    /// Put down at `at` out of a vehicle she was just in (its door, where
    /// her exit's clip ends): as [`drop_at`](Self::drop_at), but she lands
    /// at once, not when the world has stopped streaming. The ground she
    /// was riding over is in; waiting on streaming anywhere (`pending`
    /// counts the whole world's) left her hanging where she got out for
    /// as long as anything streamed (q728d, q673j: 6 s and more).
    ///
    /// From the 360 code: she is put on the ground within the exit's own
    /// call (`Rider_SnapToGroundOrFall` 0x822A23F8 finds it and places her,
    /// 0x823F8178), so no frame goes by without her. Not landed she is not
    /// drawn ([`Player::landed`]), so landing some ticks later hid her for
    /// 3 frames. With nothing under her yet she still waits for it.
    pub fn step_out_at(&mut self, physics: &Physics, at: Vec3) {
        self.drop_at(at);
        if let Some(y) = footing(physics, at) {
            self.stand_on(y);
        } else {
            self.ground_known = true;
        }
    }

    /// Put down on what is at height `y` under her: landed.
    fn stand_on(&mut self, y: f32) {
        self.character.position.y = y + 0.05;
        self.landed = true;
        self.land_from = None;
        self.ground_known = false;
        self.settled = 0;
        self.waited = 0;
        self.floor_gone = false;
    }

    /// Out of a vehicle she rode: whatever she was doing on foot before
    /// she got in is over. A swim she climbed in from (a boat boarded out
    /// of the water, GurCon003's Piranha) ends, her standing capsule back:
    /// on foot again she swims only if the water where she is now is out
    /// of her depth ([`update_swim`](Self::update_swim)). Inferred: the
    /// 360's seated rider has no on-foot state to carry (its swim lives in
    /// the on-foot controller, 0x82171330), not traced through the exit.
    pub fn out_of_the_vehicle(&mut self) {
        if let Some(s) = self.swim.take() {
            self.character.height = s.stand;
        }
    }

    /// Stood up out of a boarding seat onto the deck at `at` (world
    /// space), facing `facing`, as the 360 does once a boarding entrance
    /// has seated her (0x822A0C30 -> 0x822A1280 with its second argument
    /// 0: not put at the seat's exit entrance, 0x823F8370 -> 0x823F8178).
    pub fn stand_up_aboard(&mut self, physics: &Physics, at: Vec3, facing: f32) {
        self.out_of_the_vehicle();
        self.step_out_at(physics, at);
        self.facing = facing;
        self.tossed = false;
        self.driving = None;
        self.chase_target = None;
    }

    /// Out of a vehicle into the air (a ditch or toss, 0x822A1B70): at
    /// `at` (0.5 m over her exit's place, [`m2_engine::seats::DITCH_RISE`])
    /// going at `velocity` ([`m2_engine::seats::ditch_velocity`]), off the
    /// ground in her `Jump` (`InAir`), to land as from a jump
    /// (`JumpLandStationary` or `JumpLandMoving`). Unlike
    /// [`drop_at`](Self::drop_at) she is not put down on what is under her
    /// first: the world is already in under her.
    pub fn launch(&mut self, at: Vec3, velocity: Vec3) {
        self.character.position = at;
        self.character.velocity = velocity;
        self.character.grounded = false;
        // Set outright: held one step as it is (0x82179ED0's +0x250).
        self.character.hold = m2_engine::physics::HOLD_STEP;
        self.ground = Vec2::ZERO;
        self.run_stop = RunStop::default();
        self.leap = Leap::Air(0.0);
        self.rise = None;
        self.air_looped = true;
        self.left_ground = true;
        if let (Some((_, rig)), Some(air)) = (&mut self.model, self.clips.jump) {
            rig.animator
                .play_action(air, false, m2_engine::blend::action::JUMP);
        }
    }

    /// The floor she stands on was taken down (a state layer went): she
    /// stays where she is until the layers' models coming in have loaded
    /// (at most [`LAND_WAIT`]), then lands on the floor nearest under her.
    pub fn floor_went(&mut self) {
        self.drop_at(self.character.position);
        self.floor_gone = true;
        // She waits standing: not held in a jump's pose (the rig doesn't
        // run while she waits).
        self.leap = Leap::No;
        if let Some((_, rig)) = &mut self.model {
            rig.set_gait(Gait::Idle);
            rig.advance(0.3);
        }
    }

    /// The height of the floor or ground under her feet, within
    /// [`FLOOR_LOOK`] metres.
    pub fn floor_under(&self, physics: &Physics) -> Option<f32> {
        let feet = self.character.position + Vec3::Y * 0.5;
        physics
            .cast_ray(feet, -Vec3::Y, FLOOR_LOOK)
            .map(|(d, _)| feet.y - d)
    }

    /// A state layer went: the floor under her was at `before` with its
    /// models and is at `after` without ([`floor_under`](Self::floor_under)).
    /// If what was under her went with it she waits where her floor was
    /// for what the next layers put there ([`floor_went`](Self::floor_went));
    /// true if so. In the air over a floor that stays (a jump, playtest
    /// 8: the pad's A that closed PmcCon001's fanfare jumped her as the
    /// villa's layers went, and she hung in the jump's pose till black),
    /// nothing changes.
    pub fn layer_went(&mut self, before: Option<f32>, after: Option<f32>) -> bool {
        let at = self.character.position.y;
        let went = match (before, after) {
            (Some(b), Some(a)) if (a - b).abs() < FLOOR_SAME => false,
            (Some(_), _) => true,
            // Nothing under her before either (put down on what hasn't
            // come yet): as she stands, nothing within a step.
            (None, a) => a.is_none_or(|a| at - a > 1.0),
        };
        if !went {
            return false;
        }
        self.floor_went();
        if let Some(b) = before.filter(|&b| at > b) {
            self.character.position.y = b + 0.05;
        }
        true
    }

    /// Held on a ladder for a tick of `dt` seconds: her feet where the
    /// climb puts them, facing it, playing its clip from the start each
    /// new step (the clip's root carries her up or down the rest).
    fn hang(&mut self, l: LadderPose, dt: f32) {
        self.character.position = l.feet;
        self.character.velocity = Vec3::ZERO;
        self.facing = l.facing;
        self.landed = true;
        self.leap = Leap::No;
        let fresh = self.ladder_step != Some(l.step);
        self.ladder_step = Some(l.step);
        if let Some((_, rig)) = &mut self.model {
            if fresh && let Some(k) = rig.clips.iter().position(|c| c.hash == l.clip) {
                rig.animator.set_upper(None);
                rig.animator.play_once(k);
                rig.animator.seek(0.0);
            }
            rig.advance(dt);
        }
    }

    /// One fixed tick of `dt` seconds.
    /// Seated on an emplaced gun she mans ([`crate::combat::Manned`],
    /// placed and posed by [`crate::hijack::Hijacks::seat`]): she only
    /// looks, as [`update`](Self::update) turns the view, and her face
    /// goes on; nothing moves her or plays her on-foot clips.
    pub fn look(&mut self, physics: &Physics, intent: Intent, dt: f32) {
        let seed = &mut self.face_seed;
        self.face.step(dt, || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed >> 40) as f32 / (1u64 << 24) as f32
        });
        self.yaw += intent.look.x;
        self.pitch =
            (self.pitch + intent.look.y).clamp(self.pitch_limits()[0], self.pitch_limits()[1]);
        self.camera(physics, dt);
    }

    /// How far she looks down and up, radians: the camera's offsets'
    /// angles for her stance ([`m2_engine::pad_camera::pitch_at`]): -47.0
    /// to +50.2 degrees standing, -33.2 to +50.7 aiming in.
    /// The camera's auto-look as she aims in, as the 360's chase camera
    /// does it.
    ///
    /// From the 360 code:
    /// - The target (0x824C42E0): of the people other than her, those
    ///   whose point 0.875 m up is within the view (its dot with the view
    ///   over 0.95, 0x82DE8C28), on screen and with a clear line from the
    ///   eye; the one nearest the screen's middle.
    /// - The lock (0x824C4B70): taken as she aims in (its stance flag
    ///   changing), on that target's point; its pull on the pitch starts
    ///   at 1, and each step either pull is held to 1 less the stick's
    ///   size on its axis.
    /// - While the pitch's pull is over 0.5 and the target is over 2 m off,
    ///   the camera's pitch share is set so the view passes through it
    ///   (0x824C2A38); within 5 degrees of the target's bearing the yaw is
    ///   turned on to it by the yaw's pull (0x82DE6D78 x 5).
    /// - The yaw's pull (+0x974) is 1 only for a target that is not
    ///   drifting across the view: its body's velocity (the physics
    ///   proxy's vfunc +0x4C) along the camera's side axis (0x82855ED8,
    ///   the orientation's X) under 0.5 m/s (squared under 0.25,
    ///   0x820DABDC); else 0. A target without a body gets 0, so do the
    ///   frames she stays aimed in. The camera's one-frame flag +0x98C
    ///   (message 0x7DC67A95, sent by the on-foot input 0x824333E0 every
    ///   frame the right trigger, fire, is held past half its travel: pad
    ///   action 20, 0x8285A0E8) also sets it to 0, for the rest of the
    ///   lock (`fire`).
    ///
    /// Inferred: the side axis as the yaw's own (the camera's roll is
    /// none on foot); any stick on an axis lets that axis go
    /// (the alpha has its turn, not the stick's size); the target nearest
    /// the view's middle by its angle off the view (not by its place on
    /// screen); the pitch set through the view's own angle (not the
    /// share's bisection).
    pub fn auto_look(&mut self, look: Vec2, fire: bool, dt: f32) {
        let aiming = self.aiming && self.driving.is_none();
        if aiming && !self.look_was_aiming {
            let eye = self.eye();
            let view = self.camera_forward();
            self.look_lock = self
                .look_targets
                .iter()
                .map(|&(_, p, v)| (p, v, (p - eye).normalize_or_zero().dot(view)))
                .filter(|&(_, _, d)| d > LOOK_LOCK_COS)
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .map(|(p, v, _)| {
                    let (sy, cy) = self.yaw.sin_cos();
                    let across = v.dot(Vec3::new(cy, 0.0, -sy));
                    let yaw_k = if across * across < LOOK_LOCK_DRIFT_SQ {
                        1.0
                    } else {
                        0.0
                    };
                    (p, yaw_k, 1.0)
                });
            if let Some((p, _, _)) = self.look_lock {
                eprintln!("camera: aimed in, auto-look locks on {p:.1}");
            }
        }
        self.look_was_aiming = aiming;
        if !aiming {
            self.look_lock = None;
            return;
        }
        let Some((at, mut yaw_k, mut pitch_k)) = self.look_lock else {
            return;
        };
        if look.x != 0.0 || fire {
            yaw_k = 0.0;
        }
        if look.y != 0.0 {
            pitch_k = 0.0;
        }
        if dt > 0.01 {
            let eye = self.eye();
            let to = at - eye;
            let flat = Vec2::new(to.x, to.z);
            if flat.length() > LOOK_LOCK_NEAR && pitch_k > 0.5 {
                let pitch = to.y.atan2(flat.length());
                let [lo, hi] = self.pitch_limits();
                self.pitch = pitch.clamp(lo, hi);
            } else {
                pitch_k = 0.0;
            }
            let bearing = to.x.atan2(to.z);
            let mut turn = (bearing - self.yaw).rem_euclid(std::f32::consts::TAU);
            if turn > std::f32::consts::PI {
                turn -= std::f32::consts::TAU;
            }
            if turn.abs() < LOOK_LOCK_YAW {
                self.yaw += yaw_k * turn;
            }
        }
        self.look_lock = Some((at, yaw_k, pitch_k));
    }

    /// The aim assist's pull on the on-foot camera's yaw this frame,
    /// radians, for her own `turn` and a look stick `stick` over
    /// ([`m2_engine::aim_assist::AimAssist::step`]). Not driving, on a
    /// ladder or manning a gun (the on-foot camera's only).
    ///
    /// Inferred: the pull's target (the point 0x824C5200 passes in r7) is
    /// the person the auto-look's scan picks (0x824C42E0, the people in
    /// [`Player::look_targets`]), here the one nearest the view's middle
    /// by angle, as [`Player::auto_look`] takes it; each frame afresh.
    /// (The camera's +0x984, passed beside it, is the left stick's across
    /// and goes unused: see [`m2_engine::aim_assist`].)
    fn sticky_yaw(&mut self, turn: f32, stick: f32, fire: bool, dt: f32) -> f32 {
        if self.driving.is_some() || self.ladder.is_some() || dt <= 0.0 {
            self.aim_assist = Default::default();
            return 0.0;
        }
        let eye = self.eye();
        let view = self.camera_forward();
        let target = self
            .look_targets
            .iter()
            .map(|&(id, p, _)| (id, p, (p - eye).normalize_or_zero().dot(view)))
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(id, p, _)| (id, p));
        self.aim_assist.step(
            self.assist_set,
            target,
            eye,
            self.yaw,
            turn,
            stick,
            self.aiming,
            fire,
            dt,
        )
    }

    fn pitch_limits(&self) -> [f32; 2] {
        use m2_engine::pad_camera::{AIMING, pitch_at};
        if let Some(limits) = self.look_limits {
            limits
        } else if self.aiming {
            [pitch_at(0.0, &AIMING), pitch_at(1.0, &AIMING)]
        } else {
            PITCH_RANGE
        }
    }

    pub fn update(&mut self, physics: &Physics, intent: Intent, dt: f32) {
        self.ease_camera(dt);
        // Her face goes on while she is up; down, it stays as it was.
        if !self.down {
            let seed = &mut self.face_seed;
            self.face.step(dt, || {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 7;
                *seed ^= *seed << 17;
                (*seed >> 40) as f32 / (1u64 << 24) as f32
            });
            if let Some((_, rig)) = &mut self.model {
                rig.step_lip(dt);
            }
        }
        let fire = intent.trigger.fire;
        let pull = self.sticky_yaw(intent.look.x, intent.look_stick, fire, dt);
        self.yaw += intent.look.x + pull;
        self.pitch =
            (self.pitch + intent.look.y).clamp(self.pitch_limits()[0], self.pitch_limits()[1]);
        self.auto_look(intent.look, fire, dt);

        if let Some(l) = self.ladder {
            self.hang(l, dt);
            self.camera(physics, dt);
            return;
        }

        if !self.landed {
            // Wait for the ground and whatever stands on it, then stand on
            // what is under the spot she was put at, else on the top of
            // whatever is there.
            let p = self.character.position;
            let near = |at: Vec3| footing(physics, at);
            // Nothing under the spot yet while the layers' models still
            // come: wait for them, a while (the PMC's interior, its floor
            // 100 m over the mountain).
            self.waited = self.waited.saturating_add(1);
            let floor_coming = self.models_coming
                && self.waited < LAND_WAIT
                && (self.floor_gone || self.land_from.and_then(near).is_none());
            self.settled = if !self.ground_known && (self.streaming || floor_coming) {
                0
            } else {
                self.settled.saturating_add(1)
            };
            let top = || {
                physics
                    .cast_ray_footing(Vec3::new(p.x, 3000.0, p.z), -Vec3::Y, 6000.0)
                    .map(|d| 3000.0 - d)
            };
            if self.settled >= SETTLED
                && let Some(y) = self
                    .land_from
                    .filter(|at| at.x == p.x && at.z == p.z)
                    .and_then(near)
                    .or_else(top)
            {
                if self.floor_gone {
                    self.floor_landed = true;
                    eprintln!(
                        "player: her floor gone, she lands at y {y:.1} after {} ticks \
                         (models coming {}, top {:?})",
                        self.waited,
                        self.models_coming,
                        top()
                    );
                }
                self.stand_on(y);
            }
            self.camera(physics, dt);
            return;
        }

        if let Some(time) = self.driven.as_mut().map(|d| {
            d.time += dt;
            d.time
        }) {
            let clip = self.driven.map_or(0, |d| d.clip);
            let motion = self
                .model
                .as_ref()
                .and_then(|(_, rig)| {
                    let c = rig.clips.get(clip)?;
                    Some((c.root_motion(&rig.skeleton, time), c.info.duration))
                })
                .unwrap_or((Vec3::ZERO, 0.0));
            if let Some(s) = &mut self.since_stagger {
                *s += dt;
            }
            self.step_driven(physics, motion, dt);
            if let Some((_, rig)) = &mut self.model {
                rig.advance(dt);
            }
            self.camera(physics, dt);
            return;
        }

        if self.down {
            physics.move_character(&mut self.character, Vec3::ZERO, None, dt);
            if let Some((_, rig)) = &mut self.model {
                rig.advance(dt);
            }
            self.camera(physics, dt);
            return;
        }

        let (s, c) = self.yaw.sin_cos();
        let forward = Vec3::new(s, 0.0, c);
        // Right-handed, +y up: right is forward turned clockwise from above.
        let right = Vec3::new(-c, 0.0, s);
        // The wanted move goes back to zero after every control message
        // unless her action allows moving (its first word `TRUE` or
        // `MOVEONLY`, 0x82178630): a `FALSE` action holds her still.
        let walking = match self.moves.states.as_deref() {
            Some(t) if !self.human.allows_move(t) => Vec2::ZERO,
            _ => intent.walking(),
        };
        let direction = forward * walking.y + right * walking.x;

        // Walking, sprinting or neither: the same of her speeds on foot
        // and swimming.
        let pace = if intent.walk {
            0
        } else if intent.sprint {
            2
        } else {
            1
        };
        // Swimming, the stick's push alone sets the pace (the walk key
        // standing for its lightest, 0.25).
        let swim_push = if intent.walk {
            direction * 0.25
        } else {
            direction
        };
        if self.update_swim(physics, swim_push, self.swim_speeds[pace], dt) {
            // In the water no fall is being measured, nor is the one that
            // ended in it (invented: a dive must not cost her health). The
            // 360 sends the fall down to the water as she starts to swim
            // (0x8217C4A8, 0x8217C410); whether it costs a player anything
            // is open (docs/fidelity/gaps/swimming-from-the-air.md).
            self.fall = on_foot::FallWatch::default();
            self.camera(physics, dt);
            return;
        }
        if self.aiming && !self.was_aiming {
            self.crouch_hold = Some(on_foot::CROUCH_HOLD);
        }
        self.was_aiming = self.aiming;
        let held = match self.crouch_hold {
            Some(t) if t > 0.0 || self.run_stop.sliding.is_some() => {
                self.crouch_hold = Some(t - dt);
                true
            }
            _ => {
                self.crouch_hold = None;
                false
            }
        };
        // Bashing or picking a weapon up, she stands.
        let bashing = self.bashing.is_some() || self.picking.is_some() || self.subduing.is_some();
        // A bash whose action lets her move leaves her pace to the stick.
        let held_still = self.bashing.is_some_and(|b| !b.moves)
            || self.picking.is_some()
            || self.subduing.is_some();
        // The stick picks her pace, as the 360 player's does: its own
        // length, the walk key standing for its lightest push (0.25,
        // the least the 360's player control passes on); the full push
        // is her run, the sprint key her sprint, aimed in her crouched
        // walk ([`on_foot::pace`]). The way she goes swings round to the
        // stick's ([`on_foot::swing`]); she gets going in 0.06 s
        // ([`on_foot::Start`]); let go after a run she slides to a stop
        // ([`RunStop`]).
        let stick = Vec2::new(direction.x, direction.z);
        let push = match stick.length() {
            l if l < 1e-4 => 0.0,
            _ if intent.walk => 0.25,
            l => l.max(0.25),
        };
        // Her gun up ([`on_foot::GunUp`]), in an action that lets it stay
        // (the human state table's second words). The sprint waits for
        // the trigger, the aim and a reload to be over (the 360 asks for
        // it in the `Idle` action alone, with none of the buttons held).
        let standing_throw = self.throwing.is_some() || self.grabbing.is_some();
        self.gun_up = self.gun.step(
            on_foot::GunAsk {
                trigger: self.firing,
                aimed: self.aiming,
                moving: push > 0.0,
                sprint: intent.sprint,
                allowed: !self.holstered
                    && self.leap == Leap::No
                    && !bashing
                    && (self.aiming || !standing_throw),
            },
            dt,
        );
        let gun_up = self.gun_up;
        let sprint = intent.sprint && !self.firing && !self.aiming && self.reloading.is_none();
        let align = Vec2::new(self.facing.sin(), self.facing.cos()).dot(self.way);
        let (picked, speed) = on_foot::pace(&self.motion, push, sprint, align, self.aiming);
        let speed = if held_still || held { 0.0 } else { speed };
        self.pace = if speed > 0.0 { picked } else { Pace::Still };
        if held && stick.dot(self.way) < 1e-4 {
            // Dropping into the crouch with the stick not pushed the way
            // she slides: the slide hurries to its end (the player
            // control's message 3).
            self.run_stop.hurry();
        }
        let speed = self.start.step(speed, dt);
        if !held && !held_still {
            self.way = on_foot::swing(self.way, stick, dt);
        }
        let (slide, stop) =
            self.run_stop
                .step(&self.motion, speed, sprint, (self.aiming, gun_up), dt);
        let ground = if self.run_stop.sliding.is_some() || stop == StopEvent::Began {
            self.way * slide
        } else {
            self.way * speed
        };
        self.ground = ground;
        // Havok's ground state takes her actual velocity 95% of the way
        // there a step, at most 200 m/s² (0x8268DD08); just off a ledge
        // she steers so for 0.25 s more, capped at 100 m/s a step
        // ([`on_foot::ground_step`]). Further in the air, and from the
        // start of a jump, Havok's in-air state steers towards the stick
        // times her `MaxAirSpeed`, 7% a step, at most 50 m/s².
        self.unsupported = if self.character.grounded {
            0.0
        } else {
            self.unsupported + dt
        };
        let have = Vec2::new(self.character.velocity.x, self.character.velocity.z);
        let ground = if self.character.grounded {
            on_foot::ground_step(have, ground, on_foot::GROUND_MAX_ACCEL * dt)
        } else if self.unsupported < on_foot::LEDGE_GRACE && !matches!(self.leap, Leap::Air(_)) {
            on_foot::ground_step(have, ground, on_foot::LEDGE_MAX_CHANGE)
        } else {
            let stick = Vec2::new(direction.x, direction.z);
            on_foot::gain_step(
                have,
                stick * self.motion.max_air_speed,
                on_foot::AIR_GAIN,
                on_foot::AIR_MAX_ACCEL * dt,
            )
        };
        let wanted = Vec3::new(ground.x, 0.0, ground.y);
        use m2_engine::human_state::{self, HumanState};
        if let Some(s) = &mut self.since_stagger {
            *s += dt;
        }
        let (windup_started, launch) =
            self.jump_step(intent.jump, bashing, walking.length_squared(), dt);
        let jump = launch.then(|| self.motion.jump_speed());
        physics.move_character(&mut self.character, wanted, jump, dt);
        // A fall that hurts: the 360 measures it from where she left the
        // ground, and by her template's limits it costs her health and
        // posts `FallImpactLight` or `FallImpactHeavy`.
        let fallen = self
            .fall
            .step(!self.character.grounded, self.character.position.y)
            .and_then(|d| on_foot::fall_impact(&self.motion.falls, d).map(|f| (d, f)));
        if let Some((distance, fell)) = fallen {
            eprintln!(
                "fall: {distance:.1} m, {} damage{}",
                fell.damage,
                fell.impact
                    .map_or(String::new(), |i| format!(", {}", i.name()))
            );
            self.fell = Some(fell);
        }
        let impact = fallen.and_then(|(_, f)| f.impact);

        // Aiming, firing, throwing or bashing, she turns the camera's way.
        let aims = self.aiming || gun_up;
        let aimed = aims || self.throwing.is_some() || bashing;
        // Aiming on the move, her legs face the way she goes, or away
        // from it walking backwards, and swing round at 720 degrees a
        // second; her upper body turns to the aim ([`on_foot::AimLegs`]).
        let moving =
            (self.ground.length_squared() > 0.01).then(|| self.ground.x.atan2(self.ground.y));
        self.aim_legs = if aims && self.throwing.is_none() && !bashing {
            self.aim_legs.step(moving.map(|m| m - self.yaw))
        } else {
            AimLegs::Still
        };
        let shuffles =
            self.moves
                .of(self.shown.class)
                .map_or([None, None], |h| match self.aiming {
                    true => h.shuffle,
                    false => h.upright_shuffle,
                });
        let mut aim_rate = (self.yaw - self.last_yaw).rem_euclid(std::f32::consts::TAU);
        if aim_rate > std::f32::consts::PI {
            aim_rate -= std::f32::consts::TAU;
        }
        let aim_rate = aim_rate / dt.max(1e-4);
        self.last_yaw = self.yaw;
        let mut shuffling: Option<(usize, f32, bool)> = None;
        let legs = match (self.aim_legs, moving) {
            (AimLegs::Forward | AimLegs::Backward, Some(m)) => Some(self.aim_legs.facing(m)),
            _ => None,
        };
        let heading = if let Some(l) = legs {
            let mut d = (l - self.facing).rem_euclid(std::f32::consts::TAU);
            if d > std::f32::consts::PI {
                d -= std::f32::consts::TAU;
            }
            let step = on_foot::LEG_SWING * dt;
            self.facing += d.clamp(-step, step);
            self.turn = Turn::default();
            self.shuffle = None;
            self.body = None;
            None
        } else if aims
            && self.throwing.is_none()
            && !bashing
            && shuffles.iter().any(Option::is_some)
        {
            // Standing aimed, her feet stay put while her upper body takes
            // the aim, until it is past 60 degrees from them: then she
            // shuffles round ([`on_foot::Shuffle`]). Her body is the aim's.
            self.body = Some(self.yaw);
            if self.shuffle.is_none() {
                self.shuffle = on_foot::Shuffle::start(self.facing, self.yaw)
                    .filter(|s| shuffles[usize::from(!s.left)].is_some());
            }
            if let Some(s) = &mut self.shuffle {
                let fresh = s.time == 0.0;
                let c = shuffles[usize::from(!s.left)].unwrap_or_default();
                let length = self
                    .model
                    .as_ref()
                    .and_then(|(_, r)| r.clips.get(c))
                    .map_or(0.5, |k| k.info.duration);
                let mut feet = (self.facing - self.yaw).rem_euclid(std::f32::consts::TAU);
                if feet > std::f32::consts::PI {
                    feet -= std::f32::consts::TAU;
                }
                match s.step(length, aim_rate, feet, dt) {
                    Some((by, play)) => {
                        self.facing += by;
                        shuffling = Some((c, play, fresh));
                    }
                    None => self.shuffle = None,
                }
            }
            self.turn = Turn::default();
            None
        } else if aimed {
            self.shuffle = None;
            self.body = Some(self.yaw);
            Some(self.yaw)
        } else {
            self.shuffle = None;
            let going = (direction.length_squared() > 0.01).then(|| direction.x.atan2(direction.z));
            if going.is_some() || !self.character.grounded {
                self.body = None;
            } else if let Some(body) = self.body {
                // Standing unaimed, her feet come round to her body's heading
                // at her `MaxRotationSpeed`, with no turn clip: she is a
                // player (the 360's +0x15F1).
                self.facing =
                    feet_follow(self.facing, body, self.motion.max_rotation.to_radians(), dt);
                if self.facing == body {
                    self.body = None;
                }
            }
            going
        };
        if let Some(target) = heading {
            let accel = if aimed {
                on_foot::TURN_ACCEL_AIMED
            } else if self.start.starting() {
                on_foot::TURN_ACCEL_STARTING
            } else {
                on_foot::TURN_ACCEL
            };
            let max = if self.character.grounded {
                self.motion.max_rotation.to_radians()
            } else {
                on_foot::AIR_TURN
            };
            self.facing = self.turn.step(self.facing, target, accel, max, dt);
        } else {
            self.turn = Turn::default();
        }

        let moved = Vec2::new(self.character.velocity.x, self.character.velocity.z).length();
        // Turning on the run she leans into the turn, as the 360's
        // locomotion node ([`m2_engine::blend::RunLean`]).
        let turned = (self.facing - self.lean_facing + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.lean_facing = self.facing;
        self.lean.step(dt, moved, turned, aimed);
        let look = self.aim_forward();
        if let Some(t) = &mut self.throwing {
            *t += dt;
        }
        let (mut swap, mut switched) = (None, false);
        if let Some((_, rig)) = &mut self.model {
            // The 360's locomotion node picks the gait from her speed,
            // halfway between her paces ([`crate::scene::loco_gait`]).
            let gait = crate::scene::loco_gait(self.motion.paces, moved);
            let clips = &self.clips;
            // Aimed in she is `Crouched`, with the gun up otherwise
            // `Upright`: that stance's aim movement for what she holds
            // ([`crate::held::CROUCH_HANDLES`]).
            let aim_gait = self.moves.of(self.shown.class).and_then(|h| {
                let back = self.aim_legs == AimLegs::Backward;
                h.aim_movement(self.aiming, gun_up, gait, back)
            });
            // Carrying someone she is `Carrying`: its gait's clip, whole,
            // the gait by the carry paces ([`carry_gait`]).
            let carried = (self.carrying && !self.aiming)
                .then(|| self.moves.carry_clip(carry_gait(self.carry_paces, moved)))
                .flatten();
            // The jump: a take-off (on the run or standing), the air,
            // and a landing.
            if let Some(clip) = windup_started {
                use m2_engine::blend::action;
                let act = if self.human.is("Upright", "JumpTakeoffMoving") {
                    action::JUMP_TAKEOFF_MOVING
                } else {
                    action::JUMP_TAKEOFF_STATIONARY
                };
                eprintln!(
                    "jump: wind-up {:08x} ({}.{}), launch at {:.2} s",
                    rig.clips[clip].hash,
                    self.human.stance,
                    self.human.action,
                    match self.leap {
                        Leap::Windup(_, _, at) => at,
                        _ => 0.0,
                    }
                );
                // As the clip is authored: the 360's action driver keeps
                // the root of an action that isn't `Driven`, so the
                // take-off crouches with her feet on the ground.
                rig.animator.play_action(clip, true, act);
            } else if jump.is_some() {
                // Out of a take-off the rise is the `Jump` action's.
                let risen = matches!(self.leap, Leap::Windup(..));
                self.air_looped = false;
                // The take-off the state table picked on the press's
                // message (`JumpMoving` on a push past three quarters).
                let takeoff = if self.jump_moving {
                    clips.takeoff.or(clips.takeoff_still)
                } else {
                    clips.takeoff_still.or(clips.takeoff)
                };
                // How the jump before it ended, for the log: in the air,
                // landing (how far into the landing clip), or done.
                let was = match self.leap {
                    Leap::No => "on her feet".to_owned(),
                    Leap::Air(t) => format!("in the air {t:.2} s"),
                    Leap::Windup(t, ..) => format!("{t:.2} s into the take-off"),
                    Leap::Land(t, c) => {
                        format!("landing {t:.2} of {:.2} s", rig.clips[c].info.duration)
                    }
                };
                eprintln!("jump: take-off at {:.2} m/s, {was}", moved);
                self.leap = Leap::Air(0.0);
                self.left_ground = !self.character.grounded;
                // The original's actions for the clip, for its blend: a
                // take-off blends in, the air `Jump` snaps.
                use m2_engine::blend::action;
                let played = match takeoff {
                    Some(c) if risen => Some((c, action::JUMP)),
                    Some(c) if Some(c) == clips.takeoff => Some((c, action::JUMP_TAKEOFF_MOVING)),
                    Some(c) => Some((c, action::JUMP_TAKEOFF_STATIONARY)),
                    None => clips.jump.map(|c| (c, action::JUMP)),
                };
                self.rise = None;
                if let Some((clip, act)) = played {
                    if risen {
                        self.rise = Some((0.0, clip, act));
                    } else {
                        // As the clip is authored, as for the wind-up above.
                        rig.animator.play_action(clip, true, act);
                    }
                }
            } else {
                let states = self.moves.states.clone();
                let was_landing = matches!(self.leap, Leap::Land(..));
                // The 360 lands her the step after the one she touches
                // down on (Xenia: touching down at 0.40 s, `Jump` gives way
                // at 0.44 s; inferred, the proxy's state reaches the
                // animation driver a step later).
                self.touchdown = if self.character.grounded {
                    self.touchdown + dt
                } else {
                    0.0
                };
                let touched = self.touchdown >= m2_engine::physics::HOLD_STEP - 1e-4;
                if let Leap::Air(t) = self.leap {
                    self.left_ground |= in_the_air(self.character.grounded, t + dt);
                }
                self.leap = match self.leap {
                    Leap::Windup(..) => self.leap,
                    // The 360's jump reaches the ground state only from
                    // the in-air one (0x8217C9F0's `JumpInAir`, then
                    // `InAir`, then `OnGround`): she lands once she has
                    // been in it since the launch ([`in_the_air`]).
                    Leap::Air(_) if self.left_ground && self.character.grounded && touched => {
                        // The physics' message on touching down picks the
                        // landing by the state table; without it, by her
                        // speed as before.
                        let (fs, fc) = self.facing.sin_cos();
                        let v = self.character.velocity;
                        let message = human_state::ground_message(v.x * fs + v.z * fc);
                        let posted = states
                            .as_deref()
                            .is_some_and(|t| self.human.post(t, message));
                        let running = if posted {
                            self.human.is("Upright", "JumpLandMoving")
                        } else {
                            message == human_state::message::MOVING_ON_GROUND
                        };
                        let land = if running {
                            clips.land.or(clips.land_still)
                        } else {
                            clips.land_still.or(clips.land)
                        };
                        match land {
                            Some(clip) => {
                                // Landings snap in, and the gait after
                                // one settles in quickly (the original's
                                // blend times).
                                let act = if Some(clip) == clips.land {
                                    m2_engine::blend::action::JUMP_LAND_MOVING
                                } else {
                                    m2_engine::blend::action::JUMP_LAND_STATIONARY
                                };
                                rig.animator.play_action(clip, true, act);
                                Leap::Land(0.0, clip)
                            }
                            None => Leap::No,
                        }
                    }
                    Leap::Air(t) => {
                        let due = Self::rise_due(&mut self.rise, dt);
                        if let Some((clip, act)) = due {
                            // As the clip is authored, as the wind-up.
                            rig.animator.play_action(clip, true, act);
                        }
                        // The rise's clip over, `Complete` takes her to
                        // `InAir` `Jump`, the air's loop.
                        let over = rig
                            .animator
                            .current()
                            .is_some_and(|(c, at)| at + 1e-3 >= rig.clips[c].info.duration);
                        if !self.air_looped
                            && self.rise.is_none()
                            && over
                            && self.human.is("Upright", "Jump")
                            && let Some(t) = states.as_deref()
                            && self.human.post(t, human_state::message::COMPLETE)
                            && self.human.is("InAir", "Jump")
                            && let Some(air) = clips.jump
                        {
                            self.air_looped = true;
                            eprintln!("jump: the air's loop {:08x}", rig.clips[air].hash);
                            rig.animator
                                .play_action(air, false, m2_engine::blend::action::JUMP);
                        }
                        Leap::Air(t + dt)
                    }
                    // A standing landing gives way when she sets off.
                    Leap::Land(t, clip)
                        if t < rig.clips[clip].info.duration
                            && !(Some(clip) == clips.land_still && moved > SET_OFF) =>
                    {
                        Leap::Land(t + dt, clip)
                    }
                    Leap::Land(..) | Leap::No => Leap::No,
                };
                // The landing's clip over: `Complete`, back to the idle.
                if self.leap == Leap::No {
                    if was_landing && let Some(t) = states.as_deref() {
                        self.human.post(t, human_state::message::COMPLETE);
                    }
                    self.human = HumanState::default();
                }
            }
            // A fall that hurt plays its impact in the landing's place.
            if let Some(i) = impact
                && let Some(clip) =
                    self.moves.fall_impacts[usize::from(i == on_foot::FallImpact::Heavy)]
            {
                rig.animator
                    .play_action(clip, true, m2_assets::name_hash(i.name()));
                self.leap = Leap::Land(0.0, clip);
            }
            // A stagger plays whole in the same way (a whole-body action
            // of the `Upright` stance).
            if let Some((clip, action, driven)) = self.stagger_pending.take() {
                let (hash, length) = (rig.clips[clip].hash, rig.clips[clip].info.duration);
                eprintln!("stagger: she plays {hash:08x}");
                rig.animator.set_upper(None);
                // A driven row (`StaggerLong`'s are `gravity`): its clip's
                // root moves her, and she can still fall, until it ends.
                if driven != m2_assets::animation_table::Driven::No {
                    let falling = driven == m2_assets::animation_table::Driven::ClipFalling;
                    eprintln!(
                        "driven: {hash:08x} starts ({length:.2} s){}",
                        if falling { ", falling" } else { "" }
                    );
                    // Its rows are `FullBody`, with no locomotion under
                    // them, and it is the action she is in: the reload or
                    // the slide to a stop it cut short is over, and this
                    // step goes no further, to the gaits and what goes over
                    // her upper body, which would take her body back while
                    // the clip's root still moved her.
                    rig.animator.replay_action(clip, action);
                    rig.two_handed = false;
                    rig.shuffling = false;
                    rig.advance(dt);
                    self.leap = Leap::No;
                    self.reloading = None;
                    self.stopping = None;
                    self.run_stop = RunStop::default();
                    self.shuffle = None;
                    // Nor does the action let a raised gun stay up (its
                    // second word, +0x1D, is `FALSE`: 0x824333E0 lowers it).
                    self.gun = Default::default();
                    self.gun_up = false;
                    self.driven = Some(Driven {
                        clip,
                        hash,
                        time: dt,
                        start: self.character.position,
                        facing: self.facing,
                        falling,
                        stagger: true,
                    });
                    self.camera(physics, dt);
                    return;
                }
                rig.animator.play_action(clip, true, action);
                self.leap = Leap::Land(0.0, clip);
            }
            use m2_engine::blend::stance;
            // The clips over her upper body are set to where they stood
            // before this step, which the rig's advance then plays: from
            // their very start, for the events at it (a grab's
            // `createexplosiveprop`, 0.01 s in, puts the grenade in her
            // hand).
            let before = |t: f32| (t - dt).max(0.0);
            let leaping = self.leap != Leap::No;
            // The launcher rides on her shoulder, as when she aims it.
            let launcher = self.launcher && !self.holstered;
            let carry = if aims || launcher {
                Carry::Aim
            } else {
                Carry::Low
            };
            // A bash plays once (whole, or over her legs), then the gait
            // takes over again.
            if let Some(b) = &mut self.bashing {
                b.time += dt;
                if action_done(b.time, rig.clips[b.clip].info.duration) {
                    self.bashing = None;
                }
            }
            if let Some((clip, t)) = &mut self.subduing {
                *t += dt;
                if action_done(*t, rig.clips[*clip].info.duration) {
                    self.subduing = None;
                }
            }
            if let Some((clip, t)) = &mut self.picking {
                *t += dt;
                if action_done(*t, rig.clips[*clip].info.duration) {
                    self.picking = None;
                    // The weapon picked up is in her hands as it ends: no
                    // switch to play (inferred).
                    swap = Some(self.in_hand);
                }
            }
            // The slide to a stop plays `RunStop` over the whole body,
            // until it ends or she sets off (or jumps) again.
            match stop {
                // Jumping, the state table has no `StopMoving` to go to:
                // the take-off plays on (measured in Xenia: the stick let
                // go 0.1 s before the jump).
                // Nor aimed in: `Crouched` has none, she slides on her
                // crouched gaits (measured in Xenia too).
                StopEvent::Began if self.leap != Leap::No || self.aiming => {}
                StopEvent::Began => {
                    // For what she holds, as her gaits are.
                    let class = posed_class(self.shown.class);
                    if let Some(c) = self.moves.of(class).and_then(|h| h.run_stop) {
                        rig.animator.set_upper(None);
                        rig.animator
                            .replay_action(c, m2_engine::blend::action::RUN_STOP);
                        eprintln!(
                            "anim: run stop {:08x} from {slide:.1} m/s",
                            rig.clips[c].hash
                        );
                        self.stopping = Some(c);
                    } else {
                        eprintln!("anim: run stop from {slide:.1} m/s (no clip)");
                    }
                }
                StopEvent::Cancelled | StopEvent::Ended => self.stopping = None,
                StopEvent::None => {}
            }
            if leaping || self.aiming {
                self.stopping = None;
            }
            // The aim reference keeps time with a shuffle round alone
            // ([`Rig::shuffling`]).
            rig.shuffling = shuffling.is_some();
            if self.bashing.is_some_and(|b| !b.layered)
                || self.picking.is_some()
                || self.subduing.is_some()
                || self.stopping.is_some()
            {
                rig.two_handed = false;
            } else if let Some((c, _, fresh)) = shuffling {
                // The shuffle round plays whole, the rifle aimed.
                rig.animator.set_upper(None);
                if fresh {
                    rig.animator.play_turn(c);
                    eprintln!("anim: aimed shuffle {:08x}", rig.clips[c].hash);
                }
                rig.two_handed = rig.barrel;
            } else if leaping {
                // The jump's clips move her whole body, her arms too: the
                // action table's `Upright` and `InAir` jump rows are all
                // `FullBody` (measured in Xenia on every bone).
                rig.two_handed = false;
                rig.animator.set_upper(None);
            } else if let Some(c) = aim_gait {
                // The aim movement carries her legs and body; moving, the
                // aim's arms ride over it.
                rig.animator.stance(match self.aiming {
                    true => stance::CROUCHED,
                    false => stance::UPRIGHT,
                });
                rig.gait = gait;
                rig.play_gait(c);
                let upper = (gait != Gait::Idle).then_some(clips.aim).flatten();
                rig.animator.set_upper(upper.zip(rig.layers.clone()));
                rig.two_handed = rig.barrel;
            } else if let Some(c) = carried {
                rig.animator.stance(stance::CARRYING);
                rig.gait = gait;
                rig.play_gait(c);
                rig.animator.set_upper(None);
                rig.two_handed = false;
            } else {
                // Standing still and not aiming she is in the 360's
                // standing mode: its second idle after a while and its
                // fidget now and then ([`m2_engine::stand_idle`]), for
                // what she holds. Anything else she does starts the waits
                // again (inferred: the 360 leaves the standing mode, or
                // the action, for those).
                use m2_engine::stand_idle::{Person, StandIdle, Standing};
                rig.animator.stance(stance::UPRIGHT);
                let held = self.moves.of(self.shown.class);
                let (settled, fidget) = held.map_or((None, None), |h| (h.settled, h.fidget));
                let still = gait == Gait::Idle
                    && !aims
                    && self.bashing.is_none()
                    && self.picking.is_none()
                    && self.subduing.is_none()
                    && self.throwing.is_none()
                    && self.grabbing.is_none()
                    && self.switching.is_none()
                    && self.reloading.is_none()
                    && self.stopping.is_none();
                // The wait's random part, from where she stands (the
                // 360's is its random number; which she gets is invented).
                let at = self.character.position;
                let roll = ((at.x * 12.9898 + at.z * 78.233).sin() * 43_758.547)
                    .fract()
                    .abs();
                if still {
                    let fidget_length = fidget.map_or(0.0, |c| rig.clips[c].info.duration);
                    let person = Person {
                        aiming: false,
                        held: false,
                        has_settled: settled.is_some(),
                        // The 360's +0x1580, her feet's heading off her
                        // body's: while they come round to it after aiming
                        // ([`feet_follow`]) she is out of the second idle.
                        aim_yaw: self.body.map_or(0.0, |b| feet_off(self.facing, b)),
                        fidget_done: fidget.is_none() || self.fidgeted >= fidget_length,
                    };
                    if let Some(to) = self.stand.step(dt, person, roll) {
                        self.fidgeted = 0.0;
                        eprintln!("anim: standing {to:?}");
                    }
                    if self.stand.state == Standing::Fidget {
                        self.fidgeted += dt;
                    }
                } else {
                    self.stand = StandIdle::new(roll);
                    self.fidgeted = 0.0;
                }
                let clip = match self.stand.state {
                    Standing::Settled => settled,
                    Standing::Fidget => fidget,
                    Standing::Idle => None,
                };
                match clip.filter(|_| still) {
                    Some(c) => {
                        // A clip of the locomotion node's, as its gaits
                        // are: faded over the node's 0.3 s, from its start.
                        let fresh = rig.animator.current().is_none_or(|(i, _)| i != c);
                        rig.gait = gait;
                        rig.play_gait(c);
                        if fresh {
                            rig.animator.restart();
                        }
                        rig.animator.set_upper(None);
                        rig.two_handed = rig.barrel;
                    }
                    None => {
                        rig.hold_rifle(gait, clips, carry);
                        // A pistol is held in the right hand alone.
                        if !rig.barrel {
                            rig.two_handed = false;
                        }
                    }
                }
            }
            // A weapon switch: what she holds goes away over her upper
            // body, then the next comes up ([`crate::held`]); her pose
            // takes the new class's clips between the two.
            let free = self.bashing.is_none()
                && self.picking.is_none()
                && self.subduing.is_none()
                && self.throwing.is_none();
            // Her weapons put away or given back by the scripts change at
            // once, with no stow or take-up played: the 360's call
            // (0x823252E0) runs what the clips' stow and equip events do
            // (0x8228E250, 0x8228E438) itself. Her stance fades.
            let bare = crate::held::InHand::NOTHING;
            if self.in_hand != self.shown && (self.in_hand == bare || self.shown == bare) {
                eprintln!(
                    "anim: {}",
                    if self.in_hand == bare {
                        "weapons put away, her unarmed moves"
                    } else {
                        "weapons given back, her armed moves"
                    }
                );
                switched = true;
                swap = Some(self.in_hand);
                self.switching = None;
            }
            if self.switching.is_none() && self.in_hand != self.shown && free && swap.is_none() {
                let s = Switch::new(&self.moves, self.shown, self.in_hand, gait != Gait::Idle)
                    .timed(|c| rig.clips[c].info.duration);
                let h = |c: Option<(usize, f32)>| {
                    c.map_or("none".to_owned(), |(c, _)| {
                        format!("{:08x}", rig.clips[c].hash)
                    })
                };
                eprintln!(
                    "anim: switch {:?} to {:?}: stow {}, take up {}",
                    s.from.side,
                    s.to.side,
                    h(s.stow),
                    h(s.equip)
                );
                // Events from before the switch are not its own.
                rig.stowed = false;
                rig.equipped = false;
                self.switching = Some(s);
            }
            if let Some(s) = &mut self.switching {
                s.time += dt;
                // The weapon goes to her back at the stow clip's
                // `stowweaponright` / `stowweaponleft` (0x8228E250), the
                // take-up's clips taking over; a stow clip without the
                // event hands over at its end.
                if std::mem::take(&mut rig.stowed) && self.shown != s.to {
                    eprintln!("event: stowweapon, {:?} put away", s.from.side);
                    s.put_away();
                    swap = Some(s.to);
                }
                if std::mem::take(&mut rig.equipped) {
                    eprintln!("event: equipweapon, {:?} taken up", s.to.side);
                }
                if s.swapped() && self.shown != s.to {
                    swap = Some(s.to);
                }
                match (s.at(s.time), rig.layers.clone()) {
                    (Phase::Stow(c, t) | Phase::Equip(c, t), Some(mask)) => {
                        rig.animator.upper_at(c, mask, before(t));
                        rig.two_handed = false;
                    }
                    (Phase::Done, _) | (_, None) => switched = true,
                }
            }
            // A bash on the upper body, the legs standing as the
            // locomotion has them.
            if let Some(b) = self.bashing.filter(|b| b.layered)
                && let Some(mask) = self.moves.bash_layers.clone()
            {
                rig.animator.upper_at(b.clip, mask, before(b.time));
                rig.two_handed = false;
            }
            // A grenade in hand: the grab, then the hold looped.
            if let Some(t) = &mut self.grabbing {
                *t += dt;
                let t = *t;
                match grab_clips_of(&self.moves, self.shown.class, self.aiming) {
                    Some((grab, hold, mask)) => {
                        let grab_len = rig.clips[grab].info.duration;
                        let hold_len = rig.clips[hold].info.duration.max(1e-3);
                        if t < grab_len {
                            rig.animator.upper_at(grab, mask, before(t));
                        } else {
                            let at = before(t - grab_len);
                            rig.animator.upper_at(hold, mask, at % hold_len);
                        }
                        rig.two_handed = false;
                    }
                    None => self.grabbing = None,
                }
            }
            // Setting off the C4, likewise.
            if let Some((clip, t)) = &mut self.detonating {
                *t += dt;
                match self.moves.detonate_layers.clone() {
                    Some(mask) if *t < rig.clips[*clip].info.duration => {
                        rig.animator.upper_at(*clip, mask, before(*t));
                        rig.two_handed = false;
                    }
                    _ => self.detonating = None,
                }
            }
            // A throw plays over the upper body, whatever the legs do.
            match (self.throwing, self.throw_clip, rig.layers.clone()) {
                (Some(t), Some((clip, _)), Some(mask)) if t < rig.clips[clip].info.duration => {
                    rig.animator.upper_at(clip, mask, before(t));
                    rig.two_handed = false;
                }
                (Some(_), ..) => self.throwing = None,
                _ => {}
            }
            // Changing the clip plays over the upper body too, where a
            // switch or a throw doesn't (playtest 8: only its sound was
            // heard).
            if let Some((clip, t)) = &mut self.reloading {
                *t += dt;
                let busy = self.switching.is_some() || self.throwing.is_some() || !free;
                match rig.layers.clone() {
                    Some(mask) if *t < rig.clips[*clip].info.duration && !busy => {
                        rig.animator.upper_at(*clip, mask, before(*t));
                        rig.two_handed = false;
                    }
                    _ => self.reloading = None,
                }
            }
            // Aimed, the weapon points where the crosshair does; the
            // launcher at rest points level the way she faces.
            let (sf, cf) = self.facing.sin_cos();
            let rest = (launcher && self.throwing.is_none()).then_some(Vec3::new(sf, 0.0, cf));
            if let Some(h) = self.moves.of(posed_class(self.shown.class)) {
                rig.set_sweeps(h.aim_sweeps(self.aiming));
            }
            rig.aim_along(self.facing, gun_up.then_some(look).or(rest));
            // Play the clip at the speed she actually moves, so feet don't
            // slide (within reason: against a wall the legs keep going).
            // Her number for the clips' table rates is 0 (invented: the
            // game's entity handle is not known).
            let rate = if let Some((_, play, _)) = shuffling {
                play
            } else if leaping || self.stopping.is_some() {
                1.0
            } else {
                match aim_gait.or(carried).map(|c| rig.clips[c].info.speed) {
                    // Aiming (or carrying) and moving, its stride to her
                    // speed.
                    Some(s) if gait != Gait::Idle && s > 0.1 => moved / s,
                    Some(_) => 1.0,
                    None => rig.play_rate(gait, moved, 0),
                }
            };
            rig.advance_at(dt, rate);
        }
        if let Some(to) = swap {
            self.hold_class(to);
        }
        if switched {
            self.switching = None;
        }
        self.camera(physics, dt);
    }

    /// One step of the jump's start, as the 360 runs it
    /// ([`m2_engine::human_state`]): the press posts `JumpMoving` or
    /// `JumpStationary` (by `stick_sq`, the squared length of the stick's
    /// move), the state table answers with the take-off, and its clip's
    /// `jump` event launches her. Returns the take-off's clip on the step
    /// it starts, and whether she leaves the ground this step. Without
    /// the table or the take-off's clip she leaves on the press, as
    /// before.
    fn jump_step(
        &mut self,
        pressed: bool,
        bashing: bool,
        stick_sq: f32,
        dt: f32,
    ) -> (Option<usize>, bool) {
        use m2_engine::human_state::{self, HumanState};
        let mut windup_started = None;
        let mut launch = false;
        if self.takes_off(pressed, bashing) {
            // Whatever cut the last jump short, she starts from the idle.
            self.human = HumanState::default();
            let message = human_state::jump_message(stick_sq);
            self.jump_moving = message == human_state::message::JUMP_MOVING;
            let states = self.moves.states.clone();
            let posted = states
                .as_deref()
                .is_some_and(|t| self.human.post(t, message));
            let windup = posted
                .then(|| {
                    let moving = self.human.is("Upright", "JumpTakeoffMoving");
                    self.moves
                        .of(self.shown.class)
                        .and_then(|h| h.windup[usize::from(moving)])
                })
                .flatten();
            match windup {
                Some((clip, at)) => {
                    self.leap = Leap::Windup(0.0, clip, at);
                    windup_started = Some(clip);
                }
                None => launch = true,
            }
        } else if let Leap::Windup(t, clip, at) = self.leap {
            if !self.character.grounded && !bashing {
                // The ground went from under her: no jump. From the state
                // table (samples): both take-offs go on `Falling` to
                // `InAir` `Fall`, and that lands on `OnGround` or
                // `MovingOnGround` as a jump does, so she falls from where
                // she stood with no jump's speed, in the air loop
                // (inferred: the alpha's air clip stands for `Fall`'s).
                if let Some(t) = self.moves.states.clone() {
                    self.human.post(&t, human_state::message::FALLING);
                }
                self.leap = Leap::Air(0.0);
                self.air_looped = true;
                self.left_ground = true;
                if let (Some((_, rig)), Some(air)) = (&mut self.model, self.clips.jump) {
                    rig.animator
                        .play_action(air, false, m2_engine::blend::action::JUMP);
                }
            } else if bashing {
                // A bash cuts the take-off short (inferred, as before).
                self.leap = Leap::No;
                self.human = HumanState::default();
            } else if t + dt >= at {
                launch = true;
            } else {
                self.leap = Leap::Windup(t + dt, clip, at);
            }
        }
        if launch && let Some(t) = self.moves.states.clone() {
            // What the physics posts as she leaves the ground.
            self.human.post(&t, human_state::message::JUMP_IN_AIR);
        }
        (windup_started, launch)
    }

    /// The rise's clip once it is time for it: the take-off's plays on for
    /// her body's first 360 step off the ground.
    ///
    /// From the 360 code: the physics posts `JumpInAir` after the step that
    /// lifted her (0x82178088 calls 0x8217C9F0), so the animation changes a
    /// step after the body leaves, as it does on landing (measured in
    /// Xenia; for the launch inferred). From samples: the rise's first
    /// frame has a foot 0.17 m under her origin, and the first step lifts
    /// her 0.18 m. Played on the launch, that foot went into the road.
    fn rise_due(rise: &mut Option<(f32, usize, u32)>, dt: f32) -> Option<(usize, u32)> {
        let (t, clip, act) = rise.as_mut()?;
        *t += dt;
        let due = (*t >= m2_engine::physics::HOLD_STEP - 1e-4).then_some((*clip, *act));
        if due.is_some() {
            *rise = None;
        }
        due
    }

    /// Whether she takes off now, jump `pressed` this tick. A jump is a
    /// whole-body action (the action table's `Upright` `JUMP` row is
    /// `FullBody`): she takes off again only once the last one is over,
    /// landing and all. Spammed, a press used to launch her again while
    /// still on the ground 0.08 s into the jump (29 take-offs in 3 s on
    /// the run), or a moment after touching down, cutting the landing
    /// short (playtest 8). A press while she lands is kept for its end.
    /// Inferred from the table and the clips; the 360 code was not read.
    /// The damage `event` reached her and she lives: the stagger the 360
    /// picks for a player's character ([`m2_engine::stagger::pick`]: by
    /// a melee bash, or the long one by an explosion), if she holds a
    /// clip for it. On her feet on the ground only: the state table
    /// leads to the staggers from `Upright` actions. True if she
    /// staggers.
    /// Her mouth flapping while a line of hers plays (`on`), as the 360's
    /// voice system has every speaker's (0x822782D8, 0x82278440).
    pub fn speak(&mut self, on: bool) {
        self.face.play(
            m2_engine::face_expression::FLAP,
            if on { 1.0 } else { 0.0 },
            -1.0,
            [0.2, 0.6, 0.4, 0.9],
        );
    }

    /// Her mouth flapping for `seconds`, the length of a line she says
    /// unasked (a remark in a fight, [`crate::sound::GameAudio::remark`]):
    /// on as the line starts, off as it ends, as the 360's voice system
    /// has it for every speaker, the player included (0x822782D8 on,
    /// 0x82278440 off; the chatter's 0x822531D8 the same).
    pub fn speak_for(&mut self, seconds: f32) {
        if seconds > 0.0 {
            self.face.play(
                m2_engine::face_expression::FLAP,
                1.0,
                seconds,
                [0.2, 0.6, 0.4, 0.9],
            );
        }
    }

    /// `immune`: the scripts made her invincible (`Object.SetInvincible`,
    /// any reason, survival mode's `Survival` too): the 360's picker gives
    /// her none while `Object.GetInvincible` holds (0x8228CB80, from
    /// 0x824220B0). Aimed in she is `Crouched` (0xC8886020), when it gives
    /// her none but for a melee bash.
    /// Forgets her last stagger, so the next is not held back by the
    /// cooldown (`--stagger-check` runs its cases back to back).
    pub fn forget_stagger(&mut self) {
        self.since_stagger = None;
        self.stagger_pending = None;
    }

    /// Has her stagger from `event` if the picker gives her one and what she
    /// is doing leads to it. While a clip's root moves her ([`Driven`]) it
    /// does not: `StaggerLong` has no transition to a stagger, nor have the
    /// other driven actions (from samples, the human state table).
    pub fn stagger(&mut self, event: &m2_engine::stagger::Event, immune: bool) -> bool {
        use m2_engine::stagger::{self, Person};
        if self.down || self.driving.is_some() || self.seated || !self.character.grounded {
            return false;
        }
        if !matches!(self.leap, Leap::No | Leap::Land(..)) || self.driven.is_some() {
            return false;
        }
        // On the move: her stick picked a pace this step, what the 360
        // keeps in bits 0x3800 of her character record's +0x3C
        // (0x8217A56C, from 0x82179350) for the picker to read.
        let Some(pick) = stagger::pick(
            &Person {
                facing: self.facing,
                player: true,
                immune,
                crouched: self.aiming,
                moving: self.pace != Pace::Still,
                since: self.since_stagger,
                cooldown: stagger::COOLDOWN,
                reset: stagger::RESET,
            },
            event,
        ) else {
            return false;
        };
        if pick.stagger == stagger::Stagger::Long && !self.may_stagger_long() {
            return false;
        }
        let Some((clip, driven)) = self.moves.of(self.shown.class).and_then(|h| {
            let (s, d) = (pick.stagger as usize, pick.direction as usize);
            Some((h.staggers[s][d]?, h.staggers_driven[s][d]))
        }) else {
            return false;
        };
        eprintln!(
            "stagger: she staggers {:?} {:?}",
            pick.stagger, pick.direction
        );
        self.stagger_pending = Some((clip, pick.stagger.action(), driven));
        // Turned at once to the picker's heading, as the people are
        // (0x8241FE38).
        self.facing = pick.turn_to;
        // A stagger is one of the actions the 360 shows `Angry` on
        // (0x8241FE38).
        self.face.play(
            m2_engine::face_expression::ANGRY,
            1.0,
            m2_engine::face_expression::ANGRY_SECONDS,
            [0.5, 0.25, 0.75, 0.5],
        );
        self.since_stagger = Some(0.0);
        true
    }

    /// Whether `StaggerLong` can start from what she is doing: the human
    /// state table leads its message to `Upright` `StaggerLong` from her
    /// present action.
    ///
    /// From the 360 code: the picker (0x824220B0) only posts the message,
    /// and one the action has no transition for does nothing
    /// ([`m2_engine::human_state`]). From samples: standing or on the
    /// move, firing, reloading and the slide to a stop have it; a grab, a
    /// throw, a bash, a weapon put away or taken up, picking a weapon up,
    /// setting off C4, subduing or carrying someone, and landing do not.
    /// Holding a grenade ready it leads to `ThrowGrenadeIdle` instead,
    /// which is not ported: no stagger there either.
    fn may_stagger_long(&self) -> bool {
        let Some(states) = self.moves.states.as_deref() else {
            return true;
        };
        let (mut stance, mut action) = ("Upright", "Idle");
        if self.carrying {
            stance = "Carrying";
        } else if let Some(b) = self.bashing {
            action = if b.low { "MeleeBashLow" } else { "MeleeBash" };
        } else if self.picking.is_some() {
            action = "PickupWeapon";
        } else if self.subduing.is_some() {
            action = "SubdueAttacker";
        } else if self.throwing.is_some() {
            action = "ThrowGrenadeIdle";
        } else if self.grabbing.is_some() {
            action = "GrabGrenade";
        } else if self.detonating.is_some() {
            action = "TriggerDetonator";
        } else if self.switching.is_some() {
            action = "EquipRightIdle";
        } else if let Leap::Land(_, clip) = self.leap {
            // A fall's impact plays in the landing's place.
            let impact = self
                .moves
                .fall_impacts
                .iter()
                .position(|&i| i == Some(clip));
            action = match impact {
                Some(0) => "FallImpactLight",
                Some(_) => "FallImpactHeavy",
                None => &self.human.action,
            };
        }
        let long = m2_engine::stagger::Stagger::Long.name();
        states
            .next(stance, action, long)
            .is_some_and(|t| t.stance == "Upright" && t.action == long)
    }

    /// Whether a blast's stagger (`StaggerLong`) moves her, or is about to.
    /// She uses no weapon the while. The other driven clips, a carried
    /// person taken up or put down, are not meant: they are left as they
    /// were.
    ///
    /// From samples: `StaggerLong`'s second to fifth words are `FALSE` in
    /// the human state table, and it has no transition to a grab, a bash,
    /// a reload or the detonator. From the 360 code: the player control
    /// takes the buttons of her weapons only in an action whose third word
    /// (+0x1E) is `TRUE` (`Player_OnFootUse` 0x824333E0), and going into
    /// one where it is not stops the weapon in use (0x82280FF8 calls
    /// `Weapon_StopFire` 0x822832F8).
    pub fn staggers_long(&self) -> bool {
        let pending = self
            .stagger_pending
            .is_some_and(|(.., driven)| driven != m2_assets::animation_table::Driven::No);
        self.driven.is_some_and(|d| d.stagger) || pending
    }

    /// Whether a grenade (or a smoke) is being grabbed, held or thrown: the
    /// jump button then does nothing, and is not kept for later.
    ///
    /// From samples (the 360's own human state table): `GrabGrenade`,
    /// `HoldGrenade`, `ThrowGrenadeIdle` and `ThrowGrenadeRun`, `Upright`
    /// and `Crouched`, have no transition for `JumpMoving` or
    /// `JumpStationary`, the two messages the button posts (0x82434EC0 to
    /// 0x82434EF8). `Upright`'s idle, reloads and jump landings have both;
    /// no action of `Crouched` has either.
    /// Inferred from that: no jump. It was not seen in the original.
    fn grenade_keeps_her_down(&self) -> bool {
        self.grabbing.is_some() || self.throwing.is_some()
    }

    fn takes_off(&mut self, pressed: bool, bashing: bool) -> bool {
        if self.grenade_keeps_her_down() {
            self.jump_queued = false;
            return false;
        }
        if pressed && matches!(self.leap, Leap::Land(..)) {
            self.jump_queued = true;
        }
        let go = (pressed || self.jump_queued)
            && self.leap == Leap::No
            && self.character.grounded
            && !bashing;
        if go {
            self.jump_queued = false;
        }
        go
    }

    fn look_at(&self) -> Vec3 {
        self.foot_rig().0
    }

    /// The on-foot camera's focus and how far back along its view its eye
    /// sits, as the 360's chase camera (class 0x820F0290) places them.
    ///
    /// From the 360 code: its place and the point it looks at are each a
    /// quadratic blend of three offsets by its 0..1 pitch share
    /// ([`m2_engine::pad_camera::rig`], 0x824B95D0), the standing set
    /// (0x82DE6D7C) or, aimed in, the aiming one (0x82DE6DC4) lowered by
    /// [`m2_engine::pad_camera::AIM_DROP`] (0x824C3158); both stand at
    /// her place turned by the camera's yaw (0x824C5520). So standing and
    /// level it looks at 1.5 m up from 3 m back and 2.1 up; looking down
    /// from 3.5 up and 1.4 back at 2 up; aimed in, closer and lower.
    /// Not ported: the easing of the offsets as she changes stance (they
    /// switch at once here).
    pub fn foot_rig(&self) -> (Vec3, f32) {
        use m2_engine::pad_camera::{AIMING, STANDING, rig, t_at};
        let table = if self.aiming { &AIMING } else { &STANDING };
        // The share by her stance's own table (the pad turns it so); the
        // place by the offsets as they ease ([`Player::ease_camera`]).
        let t = t_at(self.pitch, table);
        let eased = self.cam_rig.unwrap_or_else(|| self.camera_target());
        let (place, look) = rig(t, &eased);
        let back = Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        let at = self.character.position;
        let focus = at + Vec3::Y * look[0] + back * look[1];
        let eye = at + Vec3::Y * place[0] + back * place[1];
        (focus, eye.distance(focus))
    }

    /// The eased on-foot camera's place offset `i`'s height, metres (for
    /// checks).
    pub fn camera_place_height(&self, i: usize) -> f64 {
        f64::from(self.cam_rig.unwrap_or_else(|| self.camera_target()).place[i][0])
    }

    /// Her stance's camera offsets, heights lowered as she aims
    /// (0x824C3158).
    fn camera_target(&self) -> m2_engine::pad_camera::Offsets {
        use m2_engine::pad_camera::{AIM_DROP, AIMING, STANDING};
        let (mut o, drop) = if self.aiming {
            (AIMING, AIM_DROP)
        } else {
            (STANDING, 0.0)
        };
        for p in o.place.iter_mut().chain(o.look.iter_mut()) {
            p[0] -= drop;
        }
        o
    }

    /// Eases the on-foot camera's offsets to her stance's for `dt`
    /// seconds. From the 360 code: each frame the chase camera moves each
    /// of its six points toward the stance's table keeping 0.85 of the
    /// gap each sixtieth of a second (0x824C3158 calling 0x824C64B0, which
    /// runs [`m2_engine::pad_camera::approach`] on each component with
    /// 0.85 from 0x820D2F64). Inferred: the pitch keeps following her
    /// stance's own table meanwhile (the pad's), so only the place eases.
    pub fn ease_camera(&mut self, dt: f32) {
        use m2_engine::pad_camera::approach;
        let target = self.camera_target();
        let mut now = self.cam_rig.unwrap_or(target);
        let pairs = now
            .place
            .iter_mut()
            .chain(now.look.iter_mut())
            .zip(target.place.iter().chain(target.look.iter()));
        for (cur, want) in pairs {
            for k in 0..2 {
                cur[k] = approach(cur[k], want[k], CAMERA_EASE_KEEP, dt);
            }
        }
        self.cam_rig = Some(now);
    }

    /// The point the camera turns about: above her head on foot, above the
    /// vehicle she drives. The crosshair's line passes through it, so a
    /// shot goes at what lies straight along the camera from here.
    pub fn pivot(&self) -> Vec3 {
        self.chase_target
            .map_or_else(|| self.look_at(), |(at, _)| at)
    }

    pub fn camera_forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, cy * cp)
    }

    /// Where the crosshair points: a little above the camera's way on
    /// foot and in a vehicle whose crosshair sits above the middle of the
    /// screen, as the game's reticle does.
    pub fn aim_forward(&self) -> Vec3 {
        let lift = if self.chase_target.is_some() && !self.aims_high {
            0.0
        } else {
            self.reticle_lift()
        };
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = (self.pitch + lift).sin_cos();
        Vec3::new(sy * cp, sp, cy * cp)
    }

    /// How far above the camera's line the reticle points, radians. From
    /// the 360 code the reticle stands at one place on the screen, 0.25 of
    /// the way up from its middle (`Gui.GetReticlePosition` 0x8231AAB8,
    /// [`m2_game::gui_runtime::RETICLE`]; the aim's target is picked about
    /// the same point, 0x8243B890), so the angle narrows with the lens: a
    /// fixed angle put her aim far up the screen as she zoomed in. Tanks
    /// take it too: the playthrough has theirs 0.38 of the way down.
    pub fn reticle_lift(&self) -> f32 {
        let (fov, aspect) = self.picture;
        let fov = (fov * self.lens.clamp(0.1, 2.0)).to_radians();
        (m2_game::gui_runtime::RETICLE[1] * m2_engine::projection::half_height(fov, aspect)).atan()
    }

    /// Turns the camera so the crosshair is on `target`. The eye (and on
    /// foot the point it looks at, [`Player::foot_rig`]) moves as the
    /// camera turns, so it settles over some steps.
    pub fn aim_crosshair_at(&mut self, target: Vec3) {
        for _ in 0..16 {
            let to = target - self.eye();
            let lift = self.aim_forward().y.asin() - self.camera_forward().y.asin();
            self.yaw = to.x.atan2(to.z);
            self.pitch = (to.y / to.length().max(0.01)).asin() - lift;
        }
    }

    /// Keeps the largest frustum the camera has had, for its clearance's
    /// corners (0x824BC878): the game's field of view `fov_degrees` on a
    /// screen `aspect` wide for its height ([`m2_engine::projection`]).
    pub fn keep_lens(&mut self, fov_degrees: f32, aspect: f32) {
        use m2_engine::projection::{half_height, half_width};
        self.picture = (fov_degrees, aspect);
        let fov = fov_degrees.to_radians();
        self.frustum = (
            self.frustum.0.max(2.0 * half_width(fov, aspect)),
            self.frustum.1.max(2.0 * half_height(fov, aspect)),
        );
    }

    /// Where her camera's rig puts the eye, before its clearance.
    fn rig_eye(&self) -> Vec3 {
        let (focus, reach) = self.foot_rig();
        focus - self.camera_forward() * reach
    }

    /// The point the camera's clearance sweeps from: 1.5 m over her feet
    /// ([`m2_engine::camera_clear::POINT_STANDING`]).
    fn clearance_point(&self) -> Vec3 {
        self.character.position + Vec3::Y * m2_engine::camera_clear::POINT_STANDING
    }

    /// How near `point` over her the camera may come
    /// ([`m2_engine::camera_clear::body_distance`]): off her capsule.
    fn body_distance(&self, point: Vec3, eye: Vec3, axes: m2_engine::camera_clear::Axes) -> f32 {
        let c = &self.character;
        let reach = c.height.max(2.0 * c.radius);
        m2_engine::camera_clear::body_distance(
            point,
            eye,
            axes,
            self.frustum,
            reach,
            true,
            |from, to| c.struck_by(from, to),
        )
    }

    /// Pulls the camera in toward her in front of anything between it and
    /// her, as the 360's camera clearance does
    /// ([`m2_engine::camera_clear`], 0x824BDE40): nine rays from 1.5 m over
    /// her feet to the eye and to the frustum's corners a metre in front
    /// of it, leaves included, eased by sixtieths. Never into her: it
    /// keeps off her capsule
    /// ([`m2_engine::camera_clear::body_distance`]).
    fn camera(&mut self, physics: &Physics, dt: f32) {
        use m2_engine::camera_clear::{Axes, ease, near, sweep};
        if self.frustum == (0.0, 0.0) {
            self.keep_lens(m2_engine::projection::FOV.to_degrees(), 16.0 / 9.0);
        }
        let point = self.clearance_point();
        let eye = self.rig_eye();
        let axes = Axes::looking(self.camera_forward());
        let body = self.body_distance(point, eye, axes);
        let s = sweep(point, eye, axes, self.frustum, body, |from, to| {
            physics.strike_camera(from, to)
        });
        let was = self.camera_pull;
        self.camera_pull = ease(self.camera_pull, s.blocked(), s.pressed, dt);
        self.camera_near = near(&s, self.camera_pull);
        // Each time it first pulls in half a metre, for the logs (at most
        // twenty times a run).
        static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if was < 0.5
            && self.camera_pull >= 0.5
            && TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20
        {
            eprintln!(
                "camera clearance: pulled in {:.2} m of {:.2} toward {:.2} m{}",
                self.camera_pull,
                s.length,
                s.blocked(),
                if s.pressed { ", against her" } else { "" }
            );
        }
    }

    /// Chase camera for a vehicle at `transform` rigged as `rig`, moving
    /// at `velocity` (m/s, world): turns `look`, and (unless it follows the aim) drifts
    /// back behind the vehicle's heading once it is moving and the mouse
    /// has been still for a moment, so you can look around.
    /// With a tank's camera (`rig.tank`) its camera lines up behind it while `tank`'s
    /// drive is pushed, as the 360's does.
    pub fn chase(
        &mut self,
        transform: Mat4,
        rig: ChaseRig,
        look: Vec2,
        velocity: Vec3,
        tank: ChaseDrive,
        dt: f32,
    ) {
        let speed = velocity.length();
        let f = transform.transform_vector3(Vec3::Z);
        let heading = f.x.atan2(f.z);
        if self.chase_target.is_none() {
            self.car_follow = Default::default();
            self.heli_follow = Default::default();
            // Its activation (0x824C8638): no line-up.
            self.tank_view = Default::default();
            // A new car camera starts in its chase view (mode 0).
            self.car_first_person = false;
            self.tank_pitch_held = false;
            self.heli_lift = 0.0;
            self.camera_roll = 0.0;
            self.car_target_height = None;
            if let Some(pitch) = rig.pitch {
                self.pitch = pitch;
            }
            // In a tank she starts looking the way it faces: the camera
            // won't swing round behind it by itself.
            if rig.follows_aim {
                self.yaw = heading;
            }
        }
        let target = if rig.tank.is_some() || rig.heli.is_some() {
            transform.transform_point3(rig.pivot)
        } else {
            // A car's or a boat's camera aims over it whatever way up it
            // is (0x824C03F0), not at a point that turns with it.
            let (target, held) = m2_engine::pad_camera::car_target(
                transform.w_axis.truncate(),
                heading,
                rig.pivot,
                self.car_target_height,
                dt,
            );
            self.car_target_height = Some(held);
            target
        };
        self.chase_target = Some((target, rig.distance));
        self.aims_high = rig.aims_high;
        if let Some(t) = &rig.tank {
            let share = self.tank_camera(transform, &rig, look, heading, tank, dt);
            let target = target + Vec3::Y * t.rise_at(share);
            self.chase_target = Some((target, t.distance_at(share)));
        } else {
            self.yaw += look.x;
            self.pitch = (self.pitch + look.y).clamp(rig.pitch_range.0, rig.pitch_range.1);
        }
        self.look_still = if look == Vec2::ZERO {
            self.look_still + dt
        } else {
            0.0
        };
        if let Some(h) = &rig.heli {
            // The 360's: the view's yaw is the helicopter's, lagged; its
            // pitch its own plus the nose's; it rolls with it. Her own
            // pitch is the stick's ([`m2_engine::pad_camera::HeliLook`]),
            // the lift added on top.
            let up = transform.transform_vector3(Vec3::X);
            let nose = f.y.clamp(-1.0, 1.0).asin();
            let roll = (-up.y).clamp(-1.0, 1.0).asin();
            self.pitch -= self.heli_lift;
            // R3's reset (0x824C23A0): a quarter of a second of easing back
            // behind it and to its `DefaultPitch`; a pitch look ends it
            // (inferred: any pitch turn stands for the eased input over
            // 0.1 squared).
            if tank.reset {
                self.heli_follow.recentre();
            }
            let looked = if look.y != 0.0 { 1.0 } else { 0.0 };
            self.pitch = self.heli_follow.recentring(
                self.pitch,
                -rig.pitch.unwrap_or(0.0),
                heading,
                looked,
                dt,
            );
            let (yaw, lift, rolled) = self.heli_follow.step(h, heading, nose, roll, dt);
            self.yaw = yaw;
            self.heli_lift = lift;
            self.pitch =
                (self.pitch + lift).clamp(rig.pitch_range.0 + lift, rig.pitch_range.1 + lift);
            self.camera_roll = rolled;
        } else if let Some(preset) = &rig.car {
            // The 360's drift back behind it: a turn of the stick's yaw
            // over its threshold holds the look (taken from the turn's
            // rate: over the car camera's 2 rad/s at the threshold).
            let held = look.x.abs()
                > m2_engine::pad_camera::CAR_RATES[0]
                    * m2_engine::pad_camera::CAR_YAW_THRESHOLD
                    * dt;
            // R3's reset (0x824C0DF0): the view fades back behind it.
            if tank.reset {
                self.car_follow.reset();
            }
            // The camera mode flips between the chase and the in-car
            // view, the camera reset each time (0x824C0D50, 0x824BFBA8).
            if tank.view_switch && preset.first_person.is_some() {
                self.car_first_person = !self.car_first_person;
                self.car_follow = Default::default();
                self.yaw = heading;
                self.pitch = preset.default_pitch;
                self.camera_roll = 0.0;
            }
            match preset.first_person.filter(|_| self.car_first_person) {
                Some(fp) => self.in_car_view(transform, &fp, tank.look_back),
                None => {
                    self.yaw = self.car_follow.step(
                        preset,
                        self.yaw,
                        heading,
                        [velocity.x, velocity.z],
                        held,
                        dt,
                    );
                }
            }
        } else if !rig.follows_aim && self.look_still > CHASE_HOLD && speed.abs() > 2.0 {
            let mut turn = (heading - self.yaw).rem_euclid(std::f32::consts::TAU);
            if turn > std::f32::consts::PI {
                turn -= std::f32::consts::TAU;
            }
            // Eases in over a second after the hold.
            let ease = ((self.look_still - CHASE_HOLD) / 1.0).min(1.0);
            self.yaw += turn * (1.5 * ease * dt).min(1.0);
        }
        // She rides along, so streaming and sound follow the vehicle.
        self.character.position = transform.transform_point3(Vec3::ZERO);
        self.character.velocity = Vec3::ZERO;
    }

    /// A car camera's in-car view (0x824BFDB0): the car's own frame at
    /// its preset's offset, turned down by its pitch, or half round while
    /// `back`; the stick does not turn it.
    fn in_car_view(
        &mut self,
        transform: Mat4,
        fp: &m2_engine::pad_camera::FirstPerson,
        back: bool,
    ) {
        let (at, yaw, pitch) = fp.view(back);
        let ahead = transform.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
        let side = transform.transform_vector3(Vec3::X).normalize_or(Vec3::X);
        let nose = ahead.y.clamp(-1.0, 1.0).asin();
        let roll = (-side.y).clamp(-1.0, 1.0).asin();
        let (nose, roll) = if back { (-nose, -roll) } else { (nose, roll) };
        self.yaw = ahead.x.atan2(ahead.z) + yaw;
        self.pitch = nose + pitch;
        self.camera_roll = roll;
        self.chase_target = Some((transform.transform_point3(Vec3::from_array(at)), 0.0));
    }

    /// A tank seat's camera's update after its turn `look`
    /// ([`m2_engine::pad_camera::TankView`]): the drive axis lines it up
    /// (0x824C8AD0), and its pitch limits are about the hull's pitch along
    /// the view. Returns the pitch's share of the way between them
    /// ([`m2_engine::pad_camera::TankRig::share`]).
    fn tank_camera(
        &mut self,
        transform: Mat4,
        rig: &ChaseRig,
        look: Vec2,
        heading: f32,
        tank: ChaseDrive,
        dt: f32,
    ) -> f32 {
        use m2_engine::pad_camera::{TANK_DRIVE_HELD, TankRig, TankViewIn};
        if tank.reset || tank.drive * tank.drive >= TANK_DRIVE_HELD {
            self.tank_view.line_up();
        }
        let up = transform.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
        let hull_pitch = |yaw: f32| {
            let d = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let along = (d - up * up.dot(d)).normalize_or(d);
            along.y.clamp(-1.0, 1.0).asin()
        };
        let i = TankViewIn {
            turn: [look.x, look.y],
            eased: tank.stick.map(|[y, p, _]| [y, p]),
            stick_pitch: tank.stick.map_or(0.0, |s| s[2]),
            heading,
            default_pitch: rig.pitch.unwrap_or(0.0),
            range: rig.pitch_range,
        };
        let (yaw, pitch, held) = self
            .tank_view
            .step(self.yaw, self.pitch, &i, hull_pitch, dt);
        self.yaw = yaw;
        self.pitch = pitch;
        self.tank_pitch_held = held;
        TankRig::share(pitch - hull_pitch(yaw), rig.pitch_range)
    }

    /// Pulls the camera of the vehicle she rides (`vehicle`, which its
    /// rays pass through, its box `bounds` in its own frame) in toward the
    /// point it sweeps from, as the 360's camera clearance does for every
    /// camera ([`m2_engine::camera_clear`], 0x824BDE40): from 1.5 m over
    /// her when the clearance follows her (`follow_her`, a vehicle with no
    /// car drive or fewer than three wheels,
    /// [`m2_engine::camera_clear::follows_rider`]) and she is drawn in her
    /// seat, else from where the camera's line meets the vehicle's box
    /// (0x824BDB00), nine rays, leaves included, eased by sixtieths.
    pub fn keep_chase_clear(
        &mut self,
        physics: &Physics,
        vehicle: VehicleId,
        bounds: (Vec3, Vec3),
        follow_her: bool,
        dt: f32,
    ) {
        use m2_engine::camera_clear::{
            Axes, body_distance, body_point, ease, enters_box, near, sweep,
        };
        let Some((at, distance)) = self.chase_target else {
            return;
        };
        if self.frustum == (0.0, 0.0) {
            self.keep_lens(m2_engine::projection::FOV.to_degrees(), 16.0 / 9.0);
        }
        let forward = self.camera_forward();
        let eye = at - forward * distance;
        // The in-car view is inside the car: no clearance (inferred: the
        // 360 skips it where the camera's byte +0x4E9 is set, 0x824BDE40).
        if self.car_first_person {
            self.chase_pull = 0.0;
            self.camera_near = m2_engine::projection::NEAR;
            return;
        }
        let axes = Axes::looking(forward);
        let (point, body) = if follow_her && self.seated {
            let point = self.clearance_point();
            (point, self.body_distance(point, eye, axes))
        } else {
            let Some(m) = physics.vehicle_transform(vehicle) else {
                return;
            };
            let (lo, hi) = bounds;
            let middle = m.transform_point3((lo + hi) * 0.5);
            let centre = physics.vehicle_centre(vehicle).unwrap_or(middle);
            let into = m.inverse();
            let point = body_point(eye, forward, centre, middle, |a, b| {
                enters_box(a, b, into, lo, hi)
            });
            let reach = (hi - lo).max_element();
            let body = body_distance(point, eye, axes, self.frustum, reach, false, |a, b| {
                physics.strike_vehicle(a, b, vehicle)
            });
            (point, body)
        };
        let s = sweep(point, eye, axes, self.frustum, body, |a, b| {
            physics.strike_camera_past(a, b, vehicle)
        });
        self.chase_pull = ease(self.chase_pull, s.blocked(), s.pressed, dt);
        self.camera_near = near(&s, self.chase_pull);
        self.chase_point = point;
    }

    /// Pulls a hijack's camera ([`crate::hijack_camera`]) in toward what it
    /// looks at (her chest), clear of all but `vehicle`, as
    /// [`keep_chase_clear`](Self::keep_chase_clear) does; at once on a `cut`.
    /// Inferred: her body as its radius round that point, for her clips
    /// carry her off where her capsule is (0x824BCDE8 has rays at her shape).
    pub fn keep_hijack_clear(&mut self, physics: &Physics, vehicle: VehicleId, cut: bool, dt: f32) {
        use m2_engine::camera_clear::{Axes, BODY, ease, near, sweep};
        let Some((at, distance)) = self.chase_target else {
            return;
        };
        if self.frustum == (0.0, 0.0) {
            self.keep_lens(m2_engine::projection::FOV.to_degrees(), 16.0 / 9.0);
        }
        let forward = self.camera_forward();
        let eye = at - forward * distance;
        let body = self.character.radius + BODY;
        let axes = Axes::looking(forward);
        let s = sweep(at, eye, axes, self.frustum, body, |a, b| {
            physics.strike_camera_past(a, b, vehicle)
        });
        self.chase_pull = if cut {
            s.blocked()
        } else {
            ease(self.chase_pull, s.blocked(), s.pressed, dt)
        };
        self.camera_near = near(&s, self.chase_pull);
        self.chase_point = at;
    }

    pub fn eye(&self) -> Vec3 {
        match self.chase_target {
            Some((at, distance)) => {
                let eye = at - self.camera_forward() * distance;
                eye + (self.chase_point - eye).normalize_or_zero() * self.chase_pull
            }
            None => {
                let eye = self.rig_eye();
                eye + (self.clearance_point() - eye).normalize_or_zero() * self.camera_pull
            }
        }
    }

    /// Her camera's view; through her binoculars, from the point the
    /// camera turns about above her head, with their narrower lens.
    pub fn view(&self, fov_degrees: f32, aspect: f32) -> View {
        use m2_engine::projection::{FAR, NEAR, fov_y};
        // `fov_degrees` is the game's field of view (the picture's width
        // at 4:3); the picture's height follows from the screen's shape
        // ([`m2_engine::projection`]). Scope and binoculars divide that
        // field by their zoom (the 360's binocular camera, 0x824BF700).
        // Through her scope, the binocular camera with the scope's zoom
        // (the 360's `Binoculars` state with the scope's record).
        if let Some(b) = self.scope.filter(|_| self.driving.is_none()) {
            return View::perspective(
                b.camera.eye(self.character.position, false),
                b.camera.forward(),
                fov_y(b.camera.fov(fov_degrees.to_radians()), aspect),
                aspect,
                NEAR,
                FAR,
            );
        }
        // Limp, the 360's ragdoll camera looks at her body.
        if let Some((eye, forward)) = self.limp_view {
            return View::perspective(
                eye,
                forward,
                fov_y(fov_degrees.to_radians(), aspect),
                aspect,
                NEAR,
                FAR,
            );
        }
        // Through her binoculars, the 360's binocular camera's view: from
        // 2 m above her feet, with its lens.
        if let Some(b) = self.binoculars.filter(|_| self.driving.is_none()) {
            return View::perspective(
                b.camera.eye(self.character.position, false),
                b.camera.forward(),
                fov_y(b.camera.fov(fov_degrees.to_radians()), aspect),
                aspect,
                NEAR,
                FAR,
            );
        }
        let mut view = View::perspective(
            self.eye(),
            self.camera_forward(),
            fov_y(
                (fov_degrees * self.lens.clamp(0.1, 2.0)).to_radians(),
                aspect,
            ),
            aspect,
            self.camera_near,
            FAR,
        );
        // A helicopter's lean ([`m2_engine::pad_camera::HeliFollow`]).
        if self.camera_roll != 0.0 && self.chase_target.is_some() {
            view.view = Mat4::from_rotation_z(self.camera_roll) * view.view;
        }
        view
    }

    /// `Camera.SetPitch`'s pitch message on her camera, `radians` (the
    /// 360's `0xDD8FBBCF`): a helicopter's sets its pitch (positive down,
    /// 0x824C2480), a car's its pitch offset (0x824C0DF0), and on foot it
    /// is added to the camera's 0..1 (clamped, 0x824C5E18).
    pub fn set_camera_pitch(&mut self, radians: f32) {
        use m2_engine::pad_camera::{STANDING, pitch_at, t_at};
        match (self.chase_target.is_some(), self.driving.is_some()) {
            (true, _) if self.heli_follow != Default::default() => {
                self.pitch = -radians + self.heli_lift;
            }
            (true, _) => self.pitch = radians,
            _ => {
                let t = (t_at(self.pitch, &STANDING) + radians).clamp(0.0, 1.0);
                self.pitch = pitch_at(t, &STANDING);
            }
        }
    }

    /// `Camera.SetYaw`'s yaw message on her camera, `radians` (the 360's
    /// `0xC5F069BC`); whether the camera she has took it.
    ///
    /// From the 360 code: the on-foot camera (0x824C5E18) puts its yaw
    /// (+0x608) to the way she faces plus the angle, and then adds the
    /// angle again (0x824C5F5C..0x824C5F9C). So 0, which all the scripts'
    /// calls but one pass, puts it straight behind her; the sickbay's 80
    /// degrees would turn it 160 from the way she faces. No other camera of
    /// hers reads the message: not the car's (its handler 0x824C0DF0), the
    /// helicopter's (0x824C2480), the tank's (0x824C8AD0), the turret's
    /// (0x824C94F8), the binoculars' and scope's (0x824BF888) or the limp
    /// body's (0x824C7118).
    pub fn set_camera_yaw(&mut self, radians: f32) -> bool {
        use std::f32::consts::{PI, TAU};
        let on_foot = self.chase_target.is_none()
            && self.driving.is_none()
            && !self.manning
            && self.look_limits.is_none()
            && self.binoculars.is_none()
            && self.scope.is_none()
            && self.limp_camera.is_none();
        if on_foot {
            self.yaw = (self.facing + 2.0 * radians + PI).rem_euclid(TAU) - PI;
        }
        on_foot
    }

    /// Model to world for her model, turned so its forward is her facing;
    /// seated in what she drives, its [`seat_frame`](Self::seat_frame).
    pub fn model_matrix(&self) -> Mat4 {
        if let Some(seat) = self
            .seat_frame
            .filter(|_| self.seated && (self.driving.is_some() || self.manning))
        {
            return seat;
        }
        let model_forward = self
            .model
            .as_ref()
            .and_then(|(_, rig)| rig.locomotion.as_ref())
            .map_or(Vec2::Y, |l| l.forward);
        let model_yaw = model_forward.x.atan2(model_forward.y);
        // Drawn at her position in and out of the water. From the 360
        // code: a person's transform is the proxy's own
        // (`HumanPhys_GetTransform` 0x82178338 copies the phantom's,
        // 0x82175538, with no offset), and swimming the proxy's position
        // floats at the surface (0x82171634..0x821716FC). From samples:
        // the swim strokes are authored with the pelvis at the origin
        // (the still stroke's feet 1.34 m under it), so the waterline is
        // at her hips.
        // Her lean on the run rolls the model about its z axis, at her
        // feet (the 360's post node on the root bone), on foot only.
        let lean = if self.swimming() || self.down {
            0.0
        } else {
            self.lean.angle()
        };
        // Her stance's drop ([`model_drop`]), on foot.
        let drop = if self.swimming() || self.down {
            0.0
        } else {
            model_drop(&self.human.stance)
        };
        Mat4::from_translation(self.character.position - Vec3::Y * drop)
            * Mat4::from_rotation_y(self.facing - model_yaw)
            * Mat4::from_rotation_z(lean)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    // `Subdue_Start` (0x8225BE88): she stands 1 m clear of the one she
    // subdues, facing them; without her clip there is no clip time, and
    // carrying someone she can't.
    #[test]
    fn she_subdues_from_a_metre_facing_them() {
        let mut p = Player::new(3.0, 0.0, 0.0, None);
        let target = Vec3::new(0.0, 0.0, 0.0);
        assert_eq!(p.start_subdue(target), None);
        let at = p.character.position;
        assert!((Vec3::new(at.x, 0.0, at.z) - Vec3::X * SUBDUE_CLEAR).length() < 1e-5);
        let ahead = Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
        assert!((ahead + Vec3::X).length() < 1e-5, "{ahead}");
        let mut c = Player::new(3.0, 0.0, 0.0, None);
        c.carrying = true;
        assert_eq!(c.start_subdue(target), None);
        assert!((c.character.position.x - 3.0).abs() < 1e-5);
    }

    use super::*;

    #[test]
    fn standing_unaimed_her_feet_come_round_at_her_max_rotation() {
        let r = f32::to_radians;
        // 700 degrees a second (hers): 90 degrees takes 8 frames at 60 Hz.
        let rate = r(700.0);
        let (mut feet, body, mut frames) = (0.0, r(90.0), 0);
        while feet != body {
            feet = feet_follow(feet, body, rate, 1.0 / 60.0);
            frames += 1;
        }
        assert_eq!(frames, 8);
        // More than 2 degrees apart takes her out of her second idle (the
        // 360's state 3 exit, 0x82003CF4).
        let mut stand = m2_engine::stand_idle::StandIdle::new(0.5);
        stand.state = m2_engine::stand_idle::Standing::Settled;
        stand.settle_in = 0.0;
        let person = |off: f32| m2_engine::stand_idle::Person {
            has_settled: true,
            aim_yaw: off,
            ..Default::default()
        };
        assert_eq!(stand.step(0.01, person(feet_off(0.0, r(1.0))), 0.5), None);
        assert_eq!(
            stand.step(0.01, person(feet_off(0.0, r(30.0))), 0.5),
            Some(m2_engine::stand_idle::Standing::Idle)
        );
        // The short way round: from 170 to -170 degrees goes up through 180.
        let f = feet_follow(r(170.0), r(-170.0), r(60.0), 0.1);
        assert!((f - r(176.0)).abs() < 1e-4, "{}", f.to_degrees());
    }

    // 0x824C3158: aiming in, the camera's offsets ease to the aiming rig,
    // keeping 0.85 of the gap each sixtieth, not at once.
    #[test]
    fn her_camera_eases_to_the_aimed_rig() {
        use m2_engine::pad_camera::{AIM_DROP, AIMING, STANDING};
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.ease_camera(1.0 / 60.0);
        assert_eq!(p.cam_rig.unwrap(), STANDING);
        p.aiming = true;
        p.ease_camera(1.0 / 60.0);
        let y = p.cam_rig.unwrap().place[1][0];
        let want = AIMING.place[1][0] - AIM_DROP;
        let from = STANDING.place[1][0];
        // One sixtieth: 15% of the way.
        assert!((y - (from + (want - from) * 0.15)).abs() < 1e-4, "{y}");
        for _ in 0..120 {
            p.ease_camera(1.0 / 60.0);
        }
        assert!((p.cam_rig.unwrap().place[1][0] - want).abs() < 1e-3);
    }

    // The on-foot camera's eye and focus are the 360 rig's (0x824C3158):
    // level and standing it looks at 1.5 to 2 m up from about 2 to 3 m
    // back; aimed in, the same rig lowered 0.3 m.
    #[test]
    fn her_camera_sits_where_the_360_rig_puts_it() {
        use m2_engine::pad_camera::{AIM_DROP, AIMING, STANDING, rig, t_at};
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.yaw = 0.0;
        p.pitch = 0.0;
        let (focus, reach) = p.foot_rig();
        let (place, look) = rig(t_at(0.0, &STANDING), &STANDING);
        assert!((focus.y - look[0]).abs() < 1e-5, "{focus}");
        let eye_back = place[1] - look[1];
        assert!((reach - (place[0] - look[0]).hypot(eye_back)).abs() < 1e-5);
        assert!((2.0..3.5).contains(&reach), "{reach}");
        p.aiming = true;
        let (aimed, _) = p.foot_rig();
        let (_, look) = rig(t_at(0.0, &AIMING), &AIMING);
        assert!((aimed.y - (look[0] - AIM_DROP)).abs() < 1e-5, "{aimed}");
    }

    // 0x824C42E0 / 0x824C4B70: aiming in, the camera locks on the person
    // nearest the view's middle and turns and pitches on to them; the
    // stick lets an axis go.
    #[test]
    fn aiming_in_the_camera_locks_on_the_nearest_target_in_view() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.yaw = 0.0;
        p.pitch = -0.1;
        let eye = p.eye();
        // 3 degrees to the side, a little up, 20 m off.
        let off = 3f32.to_radians();
        let target = eye + Vec3::new(off.sin(), 0.05, off.cos()) * 20.0;
        let far_off = eye + Vec3::new(1.0, 0.0, 0.3) * 20.0;
        p.look_targets = vec![(1, far_off, Vec3::ZERO), (2, target, Vec3::ZERO)];
        p.aiming = true;
        p.auto_look(Vec2::ZERO, false, 1.0 / 60.0);
        assert!((p.yaw - off).abs() < 0.02, "{}", p.yaw);
        let to = target - p.eye();
        let want = to.y.atan2(Vec2::new(to.x, to.z).length());
        assert!((p.pitch - want).abs() < 0.05, "{} {want}", p.pitch);
        // The stick on yaw lets the yaw go.
        p.yaw = 0.2;
        p.auto_look(Vec2::new(0.01, 0.0), false, 1.0 / 60.0);
        p.auto_look(Vec2::ZERO, false, 1.0 / 60.0);
        assert!((p.yaw - 0.2).abs() < 1e-6);
        // Not aimed in: no lock.
        p.aiming = false;
        p.auto_look(Vec2::ZERO, false, 1.0 / 60.0);
        assert!(p.look_lock.is_none());
    }

    // 0x824C4B70 with the camera's flag +0x98C (fire held, the right
    // trigger, pad action 20): the yaw's pull is let go for the rest of
    // the lock; the pitch still comes on.
    #[test]
    fn firing_lets_the_auto_look_yaw_go() {
        let off = 3f32.to_radians();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.yaw = 0.0;
        p.pitch = 0.0;
        let target = p.eye() + Vec3::new(off.sin(), 0.0, off.cos()) * 20.0;
        p.look_targets = vec![(1, target, Vec3::ZERO)];
        p.aiming = true;
        p.auto_look(Vec2::ZERO, true, 1.0 / 60.0);
        assert_eq!(p.yaw, 0.0);
        assert_eq!(p.look_lock.map(|l| l.1), Some(0.0));
        // Fire let go: the lock's yaw pull stays let go.
        p.auto_look(Vec2::ZERO, false, 1.0 / 60.0);
        assert_eq!(p.yaw, 0.0);
    }

    // 0x824C4B70: the yaw's pull is taken only for a target not drifting
    // across the view (under 0.5 m/s along the camera's side axis); one
    // walking toward her still gets it.
    #[test]
    fn the_auto_look_yaw_holds_off_a_target_crossing_the_view() {
        let off = 3f32.to_radians();
        for (velocity, turns) in [
            (Vec3::new(2.0, 0.0, 0.0), false),
            (Vec3::new(0.4, 0.0, 0.0), true),
            (Vec3::new(0.0, 0.0, -3.0), true),
        ] {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.yaw = 0.0;
            p.pitch = 0.0;
            let target = p.eye() + Vec3::new(off.sin(), 0.0, off.cos()) * 20.0;
            p.look_targets = vec![(1, target, velocity)];
            p.aiming = true;
            p.auto_look(Vec2::ZERO, false, 1.0 / 60.0);
            assert_eq!((p.yaw - off).abs() < 0.02, turns, "{velocity}: {}", p.yaw);
            if !turns {
                assert_eq!(p.yaw, 0.0);
            }
        }
    }

    #[test]
    fn a_scripts_yaw_turns_her_on_foot_camera_from_the_way_she_faces() {
        use std::f32::consts::TAU;
        let looking = |facing: f32, degrees: f32| {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            (p.facing, p.yaw, p.pitch) = (facing, -2.0, 0.3);
            assert!(p.set_camera_yaw(degrees.to_radians()));
            assert_eq!((p.facing, p.pitch), (facing, 0.3));
            p.yaw
        };
        // 0: straight behind her, wherever it looked.
        assert!((looking(1.0, 0.0) - 1.0).abs() < 1e-6);
        // The angle counts twice (0x824C5F80, 0x824C5F94), wrapped.
        assert!((looking(0.5, 20.0) - (0.5 + 40f32.to_radians())).abs() < 1e-5);
        assert!((looking(1.0, 80.0) - (1.0 + 160f32.to_radians() - TAU)).abs() < 1e-5);
    }

    // 0x824C0DF0, 0x824C2480, 0x824C8AD0, 0x824C94F8, 0x824BF888 and
    // 0x824C7118 don't read the message.
    #[test]
    fn a_scripts_yaw_leaves_her_other_cameras_alone() {
        type With = fn(&mut Player);
        let others: [(&str, With); 6] = [
            ("a vehicle's", |p| p.chase_target = Some((Vec3::ZERO, 5.0))),
            ("a gun's", |p| p.manning = true),
            ("a gun's limits", |p| p.look_limits = Some([-0.5, 0.5])),
            ("binoculars", |p| {
                p.binoculars = Some(Binoculars::up(0.0, 0.0))
            }),
            ("a scope", |p| p.scope = Some(Binoculars::up(0.0, 0.0))),
            ("her limp body's", |p| {
                p.limp_camera = Some(m2_engine::ragdoll_camera::RagdollCamera::start(0.0));
            }),
        ];
        for (what, with) in others {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            (p.facing, p.yaw) = (1.0, -2.0);
            with(&mut p);
            assert!(!p.set_camera_yaw(0.0), "{what}");
            assert_eq!(p.yaw, -2.0, "{what}");
        }
    }

    // 0x824BAB40 / 0x824C5098: on foot, a soldier crossing the view is
    // followed by the camera's yaw, 0.7 of his drift with a rifle (set 0)
    // and the stick still, 0.2 with it full over. (60 m off, so the eye's
    // own swing as the camera turns moves his bearing only a little.)
    #[test]
    fn the_camera_follows_a_soldier_crossing_the_crosshair() {
        for (stick, share) in [(0.0, 0.7), (1.0, 0.2)] {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.yaw = 0.0;
            p.pitch = 0.0;
            let dt = 1.0 / 60.0;
            let mut x = 0.0f32;
            let (mut turned, mut drift) = (0.0, 0.0);
            for _ in 0..60 {
                let eye = p.eye();
                let before = (x - eye.x).atan2(60.0 - eye.z);
                x += 6.0 * dt;
                let after = (x - eye.x).atan2(60.0 - eye.z);
                p.look_targets = vec![(5, Vec3::new(x, eye.y, 60.0), Vec3::new(6.0, 0.0, 0.0))];
                let yaw = p.yaw;
                let pull = p.sticky_yaw(0.0, stick, false, dt);
                p.yaw += pull;
                (turned, drift) = (p.yaw - yaw, after - before);
            }
            let r = turned / drift;
            assert!((r - share).abs() < 0.04, "stick {stick}: {r}");
        }
        // Driving: none.
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.driving = Some(0);
        p.look_targets = vec![(5, Vec3::new(1.0, 1.5, 10.0), Vec3::ZERO)];
        assert_eq!(p.sticky_yaw(0.0, 0.0, false, 1.0 / 60.0), 0.0);
    }

    fn tank_spec() -> VehicleSpec {
        VehicleSpec {
            model: 1,
            kind: "tank".into(),
            label: "amx30".into(),
            node_names: Vec::new(),
            armed: Vec::new(),
            wheels: Vec::new(),
            bounds: (Vec3::new(-1.8, 0.0, -3.3), Vec3::new(2.0, 4.2, 8.1)),
            seat: None,
            door: None,
            seating: None,
            entrances: Vec::new(),
            tracked: true,
            road_wheels: Vec::new(),
            rest: Vec::new(),
            node_wheel: Vec::new(),
            node_rolls: Vec::new(),
            mass: 32_000.0,
            turret: vec![true],
            pivot: Some(Vec3::new(0.0, 1.53, 0.55)),
            muzzle: None,
            gun: Vec::new(),
            gun_pivot: None,
            muzzle_on_gun: false,
            elevation: (0.0, 0.0),
            hull: (Vec3::new(-1.8, 0.0, -3.3), Vec3::new(1.8, 1.5, 3.3)),
            turret_box: None,
            rotors: Vec::new(),
            tilts: Vec::new(),
            bomb_bay: None,
            node_parents: Vec::new(),
            aimers: Vec::new(),
            unarmed: false,
            damage: None,
            chassis: None,
            shapes: Default::default(),
            spring_wheels: None,
            material: None,
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: Default::default(),
            turret_mass: None,
            gun_body: None,
            wreck: None,
            tuning: Default::default(),
        }
    }

    #[test]
    fn a_tank_camera_turns_about_its_focus_and_follows_the_aim() {
        use m2_engine::tuning::TankCamera;
        let mut spec = tank_spec();
        let plain = ChaseRig::of(&spec);
        assert_eq!(plain.pivot, Vec3::Y * 2.0);
        assert!(plain.follows_aim, "a tank's camera stays on the aim");
        spec.tuning.camera = Some(TankCamera {
            rig: m2_engine::pad_camera::TankRig {
                distance: 11.5,
                scale: (1.0, 1.0),
                focus: [0.0, 2.93, 0.55],
                focus_rise: 0.0,
            },
            driver: true,
            pitch: -0.15,
            pitch_range: (-0.4, 0.45),
            look: None,
        });
        let rig = ChaseRig::of(&spec);
        assert!(
            (rig.pivot - Vec3::new(0.0, 2.93, 0.55)).length() < 1e-5,
            "{rig:?}"
        );
        assert_eq!((rig.distance, rig.pitch), (11.5, Some(-0.15)));
        assert!(rig.follows_aim && rig.aims_high);
        // Getting in: she looks the way it faces, a little down, and the
        // crosshair sits above the camera's line.
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let turned = Mat4::from_rotation_y(2.0);
        p.chase(
            turned,
            rig,
            Vec2::ZERO,
            Vec3::ZERO,
            ChaseDrive::default(),
            1.0 / 60.0,
        );
        assert!((p.yaw - 2.0).abs() < 1e-5, "{}", p.yaw);
        assert!((p.pitch + 0.15).abs() < 1e-5);
        assert!(p.aim_forward().y - p.camera_forward().y > 0.1);
        // The mouse turns it, and it stays turned.
        for _ in 0..120 {
            p.chase(
                turned,
                rig,
                Vec2::new(0.005, 0.0),
                turned.transform_vector3(Vec3::Z) * 10.0,
                ChaseDrive::default(),
                1.0 / 60.0,
            );
        }
        assert!((p.yaw - 2.6).abs() < 1e-3, "{}", p.yaw);
        // Driving on with the stick let go, it lines up behind the hull
        // again (0x824C86E0): 95% of the way in a second.
        let drive = ChaseDrive {
            drive: 1.0,
            stick: Some([0.0, 0.0, 0.0]),
            reset: false,
            ..ChaseDrive::default()
        };
        for _ in 0..60 {
            p.chase(
                turned,
                rig,
                Vec2::ZERO,
                turned.transform_vector3(Vec3::Z) * 10.0,
                drive,
                1.0 / 60.0,
            );
        }
        assert!((p.yaw - 2.0).abs() < 0.6 * 0.05, "{}", p.yaw);
        // A look on the stick ends it: it stays where she turns it.
        let looking = ChaseDrive {
            drive: 1.0,
            stick: Some([0.5, 0.0, 0.0]),
            reset: false,
            ..ChaseDrive::default()
        };
        let at = p.yaw;
        p.chase(
            turned,
            rig,
            Vec2::new(0.01, 0.0),
            turned.transform_vector3(Vec3::Z) * 10.0,
            looking,
            1.0 / 60.0,
        );
        assert!((p.yaw - (at + 0.01)).abs() < 1e-5, "{}", p.yaw);
        // A car's in-car view: its own frame at the preset's offset,
        // turned down by its pitch; half round while looking back.
        let fp = m2_engine::pad_camera::FirstPerson {
            offset: [-0.4, 1.2, 0.3],
            pitch: 0.1,
            reverse_offset: [0.0, 1.5, -1.0],
            reverse_pitch: 0.0,
        };
        let mut q = Player::new(0.0, 0.0, 0.0, None);
        q.in_car_view(turned, &fp, false);
        assert!((q.yaw - 2.0).abs() < 1e-5 && (q.pitch + 0.1).abs() < 1e-5);
        let eye = turned.transform_point3(Vec3::new(-0.4, 1.2, 0.3));
        assert!((q.eye() - eye).length() < 1e-4, "{:?}", q.eye());
        q.in_car_view(turned, &fp, true);
        let back = (q.yaw - 2.0 - std::f32::consts::PI).abs();
        assert!(back < 1e-5, "{}", q.yaw);
        // Parked, R3's reset lines it up too.
        let reset = ChaseDrive {
            reset: true,
            stick: Some([0.0, 0.0, 0.0]),
            ..ChaseDrive::default()
        };
        p.chase(turned, rig, Vec2::ZERO, Vec3::ZERO, reset, 1.0 / 60.0);
        let calm = ChaseDrive {
            stick: Some([0.0, 0.0, 0.0]),
            ..ChaseDrive::default()
        };
        for _ in 0..90 {
            p.chase(turned, rig, Vec2::ZERO, Vec3::ZERO, calm, 1.0 / 60.0);
        }
        assert!((p.yaw - 2.0).abs() < 0.02, "{}", p.yaw);
        // On foot again, at the same place on the screen.
        p.chase_target = None;
        let lift = p.aim_forward().y.asin() - p.camera_forward().y.asin();
        assert!((lift - p.reticle_lift()).abs() < 1e-4, "{lift}");
    }

    /// The eye and the point it turns about on a hull at `at`, pitched as
    /// far as `look` asks, held there by the camera's limits.
    fn tank_view(rig: ChaseRig, at: Mat4, look: f32) -> (Vec3, Vec3) {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        for turn in [0.0, look] {
            let turn = Vec2::new(0.0, turn);
            let drive = ChaseDrive::default();
            p.chase(at, rig, turn, Vec3::ZERO, drive, 1.0 / 60.0);
        }
        (p.eye(), p.chase_target.unwrap().0)
    }

    /// The ZBD2000's `CameraTank` numbers through 0x824C86E0's rig, against
    /// the original as recorded in the scenes tank-view and tank-villa (Xenia,
    /// 2026-12-27): the eye's height over the vehicle's origin and its distance
    /// on the level, at rest, tipped fully down and, at the villa's edge, fully
    /// up over the drop. The hull's lean nose down (0.02 and 0.0085 rad) is
    /// inferred: both pitch limits were recorded about that much under the
    /// record's. The rig alone: no clearance is run. Within 3 cm: the rest
    /// height at the villa varied that much between the original's rides.
    #[test]
    fn a_tank_camera_sits_where_the_original_s_was_recorded() {
        let mut spec = tank_spec();
        spec.tuning.camera = Some(m2_engine::tuning::TankCamera {
            rig: m2_engine::pad_camera::TankRig {
                distance: 10.5,
                scale: (1.0, 1.0),
                focus: [0.0, 2.8, -0.5],
                focus_rise: 0.0,
            },
            driver: true,
            pitch: -0.2,
            pitch_range: (-0.5, 0.3),
            look: None,
        });
        for (lean, look, height, distance) in [
            (0.02, 0.0, 4.89, 10.74),
            (0.02, -1.0, 8.03, 9.56),
            (0.0085, 0.0, 4.87, 10.77),
            (0.0085, -1.0, 7.91, 9.65),
            (0.0085, 1.0, -0.21, 10.53),
        ] {
            let hull = Mat4::from_rotation_x(lean);
            let (eye, _) = tank_view(ChaseRig::of(&spec), hull, look);
            assert!((eye.y - height).abs() < 0.03, "{look}: {eye}");
            assert!(
                (eye.x.hypot(eye.z) - distance).abs() < 0.03,
                "{look}: {eye}"
            );
        }
    }

    /// 0x824C86E0: the point is raised straight up as the view tips up, and
    /// the distance scaled. Made-up numbers, on a hull lying over to a side.
    #[test]
    fn a_tank_camera_rises_and_comes_nearer_as_it_tips_up() {
        let mut spec = tank_spec();
        spec.tuning.camera = Some(m2_engine::tuning::TankCamera {
            rig: m2_engine::pad_camera::TankRig {
                distance: 10.0,
                scale: (1.2, 0.8),
                focus: [0.0, 3.0, 0.0],
                focus_rise: 2.0,
            },
            driver: true,
            pitch: 0.0,
            pitch_range: (-0.4, 0.4),
            look: None,
        });
        let hull = Mat4::from_rotation_z(0.3);
        let over = hull.transform_vector3(Vec3::Y * 3.0);
        for (look, rise, distance) in [(-1.0, 0.0, 12.0), (0.0, 1.0, 10.0), (1.0, 2.0, 8.0)] {
            let (eye, at) = tank_view(ChaseRig::of(&spec), hull, look);
            assert!((at - over - Vec3::Y * rise).length() < 1e-3, "{look}: {at}");
            assert!((eye.distance(at) - distance).abs() < 1e-3, "{look}: {eye}");
        }
    }

    /// Where she aims is at the game's reticle, 0.25 of the way up from
    /// the screen's middle, whatever the lens or the screen's shape.
    #[test]
    fn she_aims_at_the_reticle_through_any_lens() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.pitch = -0.3;
        for aspect in [4.0 / 3.0, 16.0 / 9.0, 21.0 / 9.0] {
            let fov = m2_engine::projection::FOV.to_degrees();
            p.keep_lens(fov, aspect);
            for lens in [1.0, 0.5] {
                p.lens = lens;
                let view = p.view(fov, aspect);
                let at = p.eye() + p.aim_forward() * 50.0;
                let clip = view.projection * view.view * at.extend(1.0);
                let (x, y) = (clip.x / clip.w, clip.y / clip.w);
                assert!(x.abs() < 1e-3 && (y - 0.25).abs() < 1e-3, "{lens}: {x} {y}");
            }
        }
    }
    use m2_engine::{CollisionShape, StaticKey};
    use m2_math::glam::Quat;

    // Out of a vehicle she lands at once though the world still streams;
    // put down elsewhere (a spawn, a teleport) she waits for it.
    #[test]
    fn stepping_out_lands_without_waiting_on_streaming() {
        let physics = ground();
        let run = |out: bool| {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.streaming = true;
            p.models_coming = true;
            let at = Vec3::new(2.0, 11.0, 3.0);
            if out {
                p.step_out_at(&physics, at);
                assert!(p.landed, "drawn from the first frame out");
                assert!((p.character.position.y - 10.05).abs() < 1e-3);
            } else {
                p.drop_at(at);
            }
            for _ in 0..30 {
                p.streaming = true;
                p.models_coming = true;
                p.update(&physics, Intent::default(), 1.0 / 60.0);
            }
            p.landed
        };
        assert!(run(true), "out of a vehicle she lands");
        assert!(!run(false), "put down while streaming she waits");
    }

    /// A driven action moves her as far as its clip's root goes (here
    /// 1 m ahead over 1 s), turned to the way she faced as it began, then
    /// ends with its clip; a wall in the way stops her
    /// (0x82179F40, 0x8217A2D0).
    #[test]
    fn a_driven_action_moves_her_by_its_clip() {
        let run = |wall: bool| {
            let mut physics = ground();
            if wall {
                physics.add_static(
                    StaticKey::Cell(2),
                    &CollisionShape::cuboid(Vec3::new(5.0, 2.0, 0.1)),
                    Vec3::new(0.0, 12.0, 0.9),
                    Quat::IDENTITY,
                );
                physics.step(1.0 / 60.0);
            }
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.character.radius = 0.4;
            p.character.position = Vec3::new(0.0, 10.0, 0.0);
            p.driven = Some(Driven {
                clip: 0,
                hash: 1,
                time: 0.0,
                start: p.character.position,
                facing: 0.0,
                falling: false,
                stagger: false,
            });
            let dt = 1.0 / 30.0;
            let mut steps = 0;
            while p.driven.is_some() && steps < 60 {
                steps += 1;
                let t = steps as f32 * dt;
                if let Some(d) = &mut p.driven {
                    d.time = t;
                }
                p.step_driven(&physics, (Vec3::Z * t.min(1.0), 1.0), dt);
            }
            (p.character.position, steps, p.driven.is_none())
        };
        let (at, steps, done) = run(false);
        assert!(done && (29..=31).contains(&steps), "{steps}");
        assert!((at.z - 1.0).abs() < 0.05 && at.x.abs() < 1e-3, "{at}");
        assert!((at.y - 10.0).abs() < 0.05, "{at}");
        let (at, _, done) = run(true);
        assert!(done && at.z < 0.9 - 0.1 - 0.35, "the wall stops her: {at}");
    }

    /// A tank on a floor 10 m up with nothing under it, tipped to rise
    /// `slope` radians ahead, its camera run as the game runs it each
    /// frame: still for half a second, then the view turned by `look`
    /// radians in one frame and held for two seconds. `drawn` is whether she
    /// is drawn in her seat: a driver under a hatch is not. Returns each
    /// frame's
    /// eye height over the floor's plane, and the pull. The camera's
    /// numbers are made up for the test.
    fn tank_camera_over_a_floor(drawn: bool, slope: f32, look: f32) -> Vec<(f32, f32)> {
        use m2_engine::tuning::TankCamera;
        let mut spec = tank_spec();
        spec.tuning.camera = Some(TankCamera {
            rig: m2_engine::pad_camera::TankRig {
                distance: 11.5,
                scale: (1.0, 1.0),
                focus: [0.0, 2.93, 0.55],
                focus_rise: 0.0,
            },
            driver: true,
            pitch: -0.15,
            pitch_range: (-0.4, 0.45),
            look: None,
        });
        let turn = Quat::from_rotation_x(-slope);
        let origin = Vec3::new(0.0, 10.0, 0.0);
        let h = 100.0;
        let v = [
            Vec3::new(-h, 0.0, -h),
            Vec3::new(h, 0.0, -h),
            Vec3::new(h, 0.0, h),
            Vec3::new(-h, 0.0, h),
        ];
        let mut physics = Physics::new();
        physics.add_static(
            StaticKey::Cell(1),
            &CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap(),
            origin,
            turn,
        );
        let id = physics.add_vehicle_turned(&spec, origin, turn);
        physics.step(1.0 / 60.0);
        // Held where it was put, on the floor.
        let at = Mat4::from_rotation_translation(turn, origin);
        let rig = ChaseRig::of(&spec);
        let up = turn * Vec3::Y;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.seated = drawn;
        (0..150)
            .map(|frame| {
                p.chase(
                    at,
                    rig,
                    Vec2::new(0.0, if frame == 30 { look } else { 0.0 }),
                    Vec3::ZERO,
                    ChaseDrive::default(),
                    1.0 / 60.0,
                );
                p.keep_chase_clear(&physics, id, spec.bounds, true, 1.0 / 60.0);
                ((p.eye() - origin).dot(up), p.chase_pull)
            })
            .collect()
    }

    /// The known dip (issue 1550): looking up swings the eye under the
    /// floor at once, and the 360's eased pull-in (0.875 kept a sixtieth,
    /// 0x82DE8C24) brings it back over some frames. The easing is kept, so
    /// this pins the dip rather than forbidding it. With her drawn in her
    /// seat (the clearance sweeps from over her) and hidden under a hatch
    /// (from the tank's box).
    #[test]
    fn a_tank_camera_dips_under_a_thin_floor_while_it_eases_in() {
        for drawn in [true, false] {
            let run = tank_camera_over_a_floor(drawn, 0.0, 1.0);
            assert!(run[..30].iter().all(|f| f.0 > 0.0 && f.1 == 0.0));
            assert_dips_and_comes_back(&run);
        }
    }

    /// Under by more than a metre as she looks up, still under by more
    /// than 0.2 m 0.2 s later, over it (to a centimetre) after about a
    /// third of a second, and staying there.
    fn assert_dips_and_comes_back(run: &[(f32, f32)]) {
        assert!(run[30].0 < -1.0, "{:?}", run[30]);
        assert!(run[42].0 < -0.2, "{:?}", run[42]);
        let back = 30 + run[30..].iter().position(|f| f.0 > -0.01).unwrap();
        assert!((48..=52).contains(&back), "{back}");
        assert!(run[back..].iter().all(|f| f.0 > -0.01));
    }

    /// On a slope with the ground behind the tank falling away, the camera
    /// stays over it with nothing to pull it in; looking up, it dips under
    /// the ground as on the flat floor, then comes back over it.
    #[test]
    fn a_tank_camera_dips_and_comes_back_on_a_slope() {
        for drawn in [true, false] {
            let level = tank_camera_over_a_floor(drawn, 0.2, 0.0);
            assert!(level.iter().all(|f| f.0 > 0.0 && f.1 == 0.0), "{level:?}");
            assert_dips_and_comes_back(&tank_camera_over_a_floor(drawn, 0.2, 1.0));
        }
    }

    fn ground() -> Physics {
        let mut p = Physics::new();
        let h = 100.0;
        let v = [
            Vec3::new(-h, 0.0, -h),
            Vec3::new(h, 0.0, -h),
            Vec3::new(h, 0.0, h),
            Vec3::new(-h, 0.0, h),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        p.add_static(
            StaticKey::Cell(1),
            &shape,
            Vec3::new(0.0, 10.0, 0.0),
            Quat::IDENTITY,
        );
        p.step(1.0 / 60.0);
        p
    }

    /// The trigger raises her gun without crouching her (0x824333E0):
    /// she runs on at her pace, aiming, and it comes down
    /// `TimeForAimState` after she lets go. Aimed in she slows to the
    /// crouched pace.
    #[test]
    fn firing_on_the_run_keeps_her_pace_and_lifts_the_gun_for_two_seconds() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..90 {
            p.update(&physics, forward, dt);
        }
        let pace = |p: &Player| Vec2::new(p.character.velocity.x, p.character.velocity.z).length();
        let run = p.motion.paces[2];
        assert!((pace(&p) - run).abs() < 0.05 && !p.gun_up);
        p.firing = true;
        for _ in 0..60 {
            p.update(&physics, forward, dt);
            assert!(p.gun_up && (pace(&p) - run).abs() < 0.05, "{}", pace(&p));
        }
        p.firing = false;
        let mut up = 0.0;
        while p.gun_up {
            p.update(&physics, forward, dt);
            up += dt;
        }
        assert!((up - on_foot::TIME_FOR_AIM_STATE).abs() < 0.05, "{up}");
        // Aimed in, she crouches.
        p.aiming = true;
        for _ in 0..60 {
            p.update(&physics, forward, dt);
        }
        assert!(p.gun_up && pace(&p) < run * 0.5, "{}", pace(&p));
        // Into a seat, it is down.
        p.off_foot();
        assert!(!p.gun_up);
    }

    #[test]
    fn lands_then_runs_where_the_camera_faces() {
        let physics = ground();
        // Camera facing +x.
        let mut p = Player::new(0.0, 0.0, std::f32::consts::FRAC_PI_2, None);
        let dt = 1.0 / 60.0;
        // A few quiet ticks, then she lands.
        for _ in 0..usize::from(SETTLED) {
            assert!(!p.landed);
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.landed);
        assert!((p.character.position.y - 10.0).abs() < 0.2);
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        // The full push is her run (Jennifer's 7 m/s), reached in 0.06 s;
        // the way she goes swings from where she faced to the camera's.
        for _ in 0..120 {
            p.update(&physics, forward, dt);
        }
        let at = p.character.position;
        assert!((at.x - 13.2).abs() < 0.5, "{at}");
        assert!((p.character.velocity.x - JENNIFER.paces[2]).abs() < 0.05);
        assert!(at.z.abs() < 0.6, "{at}");
        assert!((p.facing - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
        // The camera is behind her and above.
        let eye = p.eye();
        assert!(eye.x < at.x && eye.y > at.y, "{eye}");
    }

    /// The on-foot measures the animation thread reports before and after
    /// (`cargo test -p m2-alpha on_foot_measures -- --nocapture`): a
    /// standing jump's height and time in the air, a half turn, the time
    /// to her run, and how far she slides letting go after a sprint.
    #[test]
    fn on_foot_measures() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let fresh = || {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            for _ in 0..usize::from(SETTLED) {
                p.update(&physics, Intent::default(), dt);
            }
            assert!(p.landed);
            for _ in 0..10 {
                p.update(&physics, Intent::default(), dt);
            }
            p
        };
        // The jump.
        let mut p = fresh();
        let floor = p.character.position.y;
        let jump = Intent {
            jump: true,
            ..Intent::default()
        };
        p.update(&physics, jump, dt);
        let (mut top, mut air) = (0.0f32, dt);
        while !p.character.grounded && air < 3.0 {
            p.update(&physics, Intent::default(), dt);
            top = top.max(p.character.position.y - floor);
            air += dt;
        }
        // A half turn: the camera's yaw stays, she turns to run back.
        let mut q = fresh();
        let back = Intent {
            movement: -Vec2::Y,
            ..Intent::default()
        };
        let mut turn = 0.0;
        while (q.facing.abs() - std::f32::consts::PI).abs() > 0.02 && turn < 2.0 {
            q.update(&physics, back, dt);
            turn += dt;
        }
        // To her run, and the slide after a sprint.
        let mut r = fresh();
        let run = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        let mut to_run = 0.0;
        while r.character.velocity.length() < JENNIFER.paces[2] - 0.05 && to_run < 3.0 {
            r.update(&physics, run, dt);
            to_run += dt;
        }
        let sprint = Intent {
            sprint: true,
            ..run
        };
        for _ in 0..90 {
            r.update(&physics, sprint, dt);
        }
        let from = r.character.position;
        for _ in 0..60 {
            r.update(&physics, Intent::default(), dt);
        }
        let slid = (r.character.position - from).length();
        // Aiming in from a sprint, stick still forward: she slides into
        // the crouch, then walks crouched.
        let mut s = fresh();
        for _ in 0..150 {
            s.update(&physics, sprint, dt);
        }
        s.aiming = true;
        let from = s.character.position;
        let mut slide_time = 0.0;
        let mut sliding = false;
        let mut aim_slid = 0.0;
        for i in 0..120 {
            s.update(&physics, sprint, dt);
            if s.run_stop.sliding.is_some() {
                sliding = true;
                slide_time = (i + 1) as f32 * dt;
                aim_slid = (s.character.position - from).length();
            }
        }
        for _ in 0..60 {
            s.update(&physics, sprint, dt);
        }
        let crouched = s.character.velocity.length();
        eprintln!(
            "on foot: jump {top:.2} m, {air:.2} s in the air; half turn {turn:.2} s; \
             to run {to_run:.2} s; slide after a sprint {slid:.2} m; \
             aim-in from a sprint: slides {aim_slid:.2} m, ends {slide_time:.2} s in, \
             then {crouched:.2} m/s crouched"
        );
        assert!(sliding);
        assert!((aim_slid - 7.8).abs() < 0.6, "{aim_slid}");
        assert!((crouched - 1.5).abs() < 0.05, "{crouched}");
        assert!((top - 1.0).abs() < 0.06, "{top}");
        assert!((air - 0.70).abs() < 0.05, "{air}");
        assert!((0.3..0.45).contains(&turn), "{turn}");
        assert!(to_run < 0.15, "{to_run}");
        assert!((slid - 1.5).abs() < 0.3, "{slid}");
    }

    // Playtest 8: the pad's A that closed the contract's fanfare jumped
    // her as the villa's layers went, and the 1.5 m look under her feet
    // found nothing: she hung in the jump's pose until black. In the air
    // over a floor that stays she comes down; if it went, she waits where
    // it was, standing.
    #[test]
    fn a_layer_going_while_she_jumps_over_her_floor_leaves_her_jumping() {
        let physics = ground();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let dt = 1.0 / 60.0;
        for _ in 0..usize::from(SETTLED) {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.landed);
        let floor = p.floor_under(&physics).unwrap();
        p.character.position.y = floor + 1.6;
        let before = p.floor_under(&physics);
        assert!(!p.layer_went(before, p.floor_under(&physics)));
        assert!(p.landed);
        for _ in 0..90 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!((p.character.position.y - floor).abs() < 0.2, "came down");
        p.character.position.y = floor + 1.6;
        assert!(p.layer_went(Some(floor), None));
        assert!(!p.landed);
        assert!((p.character.position.y - floor).abs() < 0.1, "waits on it");
    }

    #[test]
    fn out_of_her_depth_she_swims_at_the_surface_and_stands_where_it_shallows() {
        // The ground at y 10, the sea at 12: 2 m deep, out of her depth.
        let mut physics = ground();
        physics.set_water(12.0);
        let mut p = Player::new(0.0, 0.0, std::f32::consts::FRAC_PI_2, None);
        // Jennifer's `SwimWalkSpeed`, `SwimJogSpeed` and `SwimRunSpeed`.
        p.swim_speeds = [1.0, 2.0, 3.0, 5.0];
        let dt = 1.0 / 60.0;
        for _ in 0..usize::from(SETTLED) {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.landed);
        let forward = Intent {
            movement: Vec2::Y,
            sprint: true,
            ..Intent::default()
        };
        for _ in 0..60 {
            p.update(&physics, forward, dt);
        }
        assert!(p.swimming());
        let at = p.character.position;
        // At her full swimming speed, the larger of `SwimRunSpeed` and
        // `SwimSprintSpeed` (5 m/s by default), reached half way a step.
        assert!((at.x - 5.0).abs() < 0.4, "{at}");
        // Her position (the swim shape's bottom) floats up to the surface.
        for _ in 0..180 {
            p.update(&physics, Intent::default(), dt);
        }
        let at = p.character.position;
        assert!((at.y - 12.0).abs() < 0.05, "{at}");
        // At 0.8 m over the ground she still swims (the 360 stands her up
        // only once the ground holds the swim shape more than its radius
        // out of the water)...
        physics.set_water(10.8);
        for _ in 0..120 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.swimming());
        // ...and with the sea gone below the ground she settles on it and
        // stands.
        physics.set_water(9.5);
        for _ in 0..120 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(!p.swimming());
    }

    /// On the ground of [`ground`], at y 10, with a body that draws nothing
    /// (her jump's states run only with one).
    fn on_the_bed(physics: &Physics) -> Player {
        let body = (crate::npc::tests::empty_model(), crate::npc::empty_rig());
        let mut p = Player::new(0.0, 0.0, 0.0, Some(body));
        p.swim_speeds = [1.0, 2.0, 3.0, 5.0];
        for _ in 0..usize::from(SETTLED) + 1 {
            p.update(physics, Intent::default(), 1.0 / 60.0);
        }
        assert!(p.landed);
        p
    }

    /// Put out of a car 84 m under the surface, going down at 39.4 m/s
    /// with the bed 47 m lower (ChiCon003, 2027-01-01), she swims, as the
    /// 360's in-air state has it (0x82171270). Before, she fell to the bed
    /// and took the whole drop.
    #[test]
    fn put_out_of_a_vehicle_in_mid_water_she_swims_and_never_reaches_the_bed() {
        let mut physics = ground();
        let mut p = on_the_bed(&physics);
        physics.set_water(141.0);
        let tall = p.character.height;
        // In the air by the state table, as from a jump.
        p.human = m2_engine::human_state::HumanState {
            stance: "Upright".to_owned(),
            action: "Jump".to_owned(),
        };
        p.launch(Vec3::new(0.0, 57.0, 0.0), Vec3::new(0.0, -39.4, 0.0));
        let dt = 1.0 / 60.0;
        let (mut swam, mut lowest) = (None, f32::INFINITY);
        for k in 0..60 * 25 {
            p.update(&physics, Intent::default(), dt);
            lowest = lowest.min(p.character.position.y);
            assert!(p.fell.is_none(), "hurt {k} steps on: {:?}", p.fell);
            if p.swimming() && swam.is_none() {
                swam = Some(k);
            }
        }
        // The held step (1/30 s, two of these) runs first.
        assert_eq!(swam, Some(2));
        assert!(lowest > 54.0, "{lowest}");
        assert!((p.character.position.y - 141.0).abs() < 0.1);
        assert!(p.character.height < tall);
        // Nothing of the jump is left to hold her still in the water.
        assert_eq!(p.human, Default::default());
        assert!(!p.leaping());
    }

    /// A jump off a quay into 30 m of water does the same.
    #[test]
    fn a_jump_from_a_quay_into_deep_water_ends_in_a_swim() {
        let mut physics = ground();
        physics.set_water(40.0);
        // Its top 2 m over the water, its edge 1 m ahead of her.
        let quay = CollisionShape::cuboid(Vec3::new(5.0, 16.0, 5.0));
        physics.add_static(
            StaticKey::Cell(7),
            &quay,
            Vec3::new(0.0, 26.0, -4.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut p = on_the_bed(&physics);
        assert!((p.character.position.y - 42.0).abs() < 0.2);
        let run = |jump| Intent {
            movement: Vec2::Y,
            sprint: true,
            jump,
            ..Intent::default()
        };
        let (mut entered, mut lowest) = (None, f32::INFINITY);
        for k in 0..60 * 15 {
            let leaping = p.leap;
            let go = if entered.is_none() {
                run(k == 0)
            } else {
                Intent::default()
            };
            p.update(&physics, go, 1.0 / 60.0);
            lowest = lowest.min(p.character.position.y);
            assert!(p.fell.is_none(), "hurt {k} steps on: {:?}", p.fell);
            if p.swimming() && entered.is_none() {
                entered = Some(leaping);
            }
        }
        assert!(matches!(entered, Some(Leap::Air(_))), "{entered:?}");
        assert!(lowest > 37.0, "{lowest}");
        assert!((p.character.position.y - 40.0).abs() < 0.1);
    }

    /// Onto dry ground, or through water too shallow to swim in, a fall
    /// lands and hurts as before; wading she does not swim.
    #[test]
    fn a_fall_onto_ground_or_into_shallow_water_still_lands_and_hurts() {
        for water in [None, Some(10.5)] {
            let mut physics = ground();
            if let Some(w) = water {
                physics.set_water(w);
            }
            let mut p = on_the_bed(&physics);
            p.launch(Vec3::new(0.0, 30.0, 0.0), Vec3::ZERO);
            let mut fell = None;
            for _ in 0..60 * 4 {
                p.update(&physics, Intent::default(), 1.0 / 60.0);
                assert!(!p.swimming(), "{water:?}");
                fell = fell.or(p.fell.take());
            }
            let fell = fell.expect("hurt");
            assert_eq!(fell.damage, on_foot::HERO_FALLS.damage_heavy, "{water:?}");
            assert!(p.character.grounded && !p.leaping());
            assert!((p.character.position.y - 10.0).abs() < 0.2);
            let forward = Intent {
                movement: Vec2::Y,
                ..Intent::default()
            };
            for _ in 0..60 {
                p.update(&physics, forward, 1.0 / 60.0);
                assert!(!p.swimming(), "{water:?}");
            }
            assert!(p.character.position.z > 2.0);
        }
    }

    /// The take-off is as it was: no swim starts in it, and the jump's
    /// first step on the ground is not in the air yet ([`in_the_air`]).
    #[test]
    fn water_takes_her_in_the_air_but_not_in_a_take_off_or_a_held_step() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        assert!(p.water_takes());
        p.leap = Leap::Windup(0.0, 7, 0.1);
        assert!(!p.water_takes());
        p.leap = Leap::Air(0.0);
        p.left_ground = false;
        assert!(!p.water_takes());
        p.left_ground = true;
        assert!(p.water_takes());
        p.launch(Vec3::ZERO, Vec3::ZERO);
        assert!(!p.water_takes());
        p.character.hold = 0.0;
        assert!(p.water_takes());
    }

    #[test]
    fn stood_up_on_a_boats_deck_out_of_the_water_she_stands_and_does_not_swim() {
        // The sea floor at y 10, the sea at 12: out of her depth. A deck
        // (a boat's hull top, the Piranha's 1.55 m up its model, about
        // 1.4 m over the water) at 13.4.
        let mut physics = ground();
        physics.set_water(12.0);
        let deck = CollisionShape::cuboid(Vec3::new(1.4, 0.5, 3.0));
        physics.add_static(
            StaticKey::Cell(7),
            &deck,
            Vec3::new(0.0, 12.9, 6.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut p = Player::new(0.0, 0.0, std::f32::consts::FRAC_PI_2, None);
        p.swim_speeds = [1.0, 2.0, 3.0, 5.0];
        let dt = 1.0 / 60.0;
        for _ in 0..usize::from(SETTLED) {
            p.update(&physics, Intent::default(), dt);
        }
        for _ in 0..120 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.swimming(), "swims before she boards");
        // She climbs in by a boarding entrance, and is stood up at the
        // seat, 0.65 m down in the hull (the Piranha's hardpoint is at
        // 0.90, its hull top over it at 1.55).
        p.driving = Some(0);
        p.stand_up_aboard(&physics, Vec3::new(0.0, 12.75, 6.0), 0.0);
        for k in 0..300 {
            p.update(&physics, Intent::default(), dt);
            assert!(!p.swimming(), "swims {k} steps after standing up");
        }
        let at = p.character.position;
        assert!((at.y - 13.4).abs() < 0.1, "on the deck: {at}");
        assert!(p.driving.is_none());
    }

    #[test]
    fn she_swims_in_a_river_or_pool_the_water_heights_give() {
        // No sea; a pool over the ground's middle (x, z -16..16), its
        // surface 2 m over the ground at y 10.
        let mut physics = ground();
        physics.set_inland(std::sync::Arc::new(m2_assets::water::WaterHeights {
            columns: 2,
            rows: 2,
            cell: 32.0,
            origin: [-16.0, -16.0],
            heights: vec![12.0; 4],
            wet: Vec::new(),
        }));
        let mut p = Player::new(0.0, 0.0, std::f32::consts::FRAC_PI_2, None);
        let dt = 1.0 / 60.0;
        for _ in 0..usize::from(SETTLED) {
            p.update(&physics, Intent::default(), dt);
        }
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        p.update(&physics, forward, dt);
        assert!(p.swimming());
        for _ in 0..240 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!((p.character.position.y - 12.0).abs() < 0.05);
    }

    // #1751: an underpass in Maracaibo below the sea's level was swum in.
    // The ground at y 10, the sea at 12.
    #[test]
    fn below_the_seas_level_she_swims_only_where_the_heights_have_water() {
        const DRY: f32 = m2_assets::water::NO_WATER;
        let mut physics = ground();
        physics.set_water(12.0);
        let heights = |heights: Vec<f32>| {
            std::sync::Arc::new(m2_assets::water::WaterHeights {
                columns: 3,
                rows: 2,
                cell: 8.0,
                origin: [-8.0, -4.0],
                heights,
                wet: Vec::new(),
            })
        };
        let dt = 1.0 / 60.0;
        let start = |physics: &Physics| {
            let mut p = Player::new(0.0, 0.0, std::f32::consts::FRAC_PI_2, None);
            p.swim_speeds = [1.0, 2.0, 3.0, 5.0];
            for _ in 0..usize::from(SETTLED) + 30 {
                p.update(physics, Intent::default(), dt);
            }
            p
        };
        // No water at any point round her: she stands on the ground.
        physics.set_inland(heights(vec![DRY; 6]));
        let p = start(&physics);
        assert!(!p.swimming());
        assert!((p.character.position.y - 10.0).abs() < 0.2);
        assert!(p.dry_below_sea);
        assert!(physics.water_reason(0.0, 0.0).contains("no water"));
        // The sea at the points west of her only: she swims in the cell
        // they bound (x -8..0), and stands once past it.
        physics.set_inland(heights(vec![12.0, DRY, DRY, 12.0, DRY, DRY]));
        let mut p = start(&physics);
        let tall = p.character.height;
        p.swim_at(Vec3::new(-6.0, 12.0, 0.0));
        p.update(&physics, Intent::default(), dt);
        assert!(p.swimming());
        assert!(p.character.height < tall);
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..90 {
            // By where she is as the step starts.
            let wet = p.character.position.x < 0.0;
            p.update(&physics, forward, dt);
            assert_eq!(p.swimming(), wet);
        }
        assert!(p.character.position.x > 0.0, "{}", p.character.position);
        assert_eq!(p.character.height, tall);
    }

    // Out of the water onto a ledge under a quay too low to stand under
    // (GurCon005: stood up there, her head in the quay, and never moved
    // again): she swims on until she is out from under it, then stands.
    #[test]
    fn under_a_low_roof_she_stays_swimming_until_she_can_stand() {
        let mut physics = ground();
        physics.set_water(9.5);
        // The quay's underside 1.5 m over the ledge, to 3 m before her.
        physics.add_static(
            StaticKey::Cell(2),
            &CollisionShape::cuboid(Vec3::new(3.0, 0.5, 3.0)),
            Vec3::new(0.0, 12.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let dt = 1.0 / 60.0;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..usize::from(SETTLED) + 1 {
            p.update(&physics, Intent::default(), dt);
        }
        let tall = p.character.height;
        p.swim_at(Vec3::new(0.0, 10.05, 0.0));
        let forward = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..60 * 5 {
            p.update(&physics, forward, dt);
            if p.character.position.z < 2.9 {
                assert!(p.swimming(), "{}", p.character.position);
            }
        }
        assert!(!p.swimming(), "{}", p.character.position);
        assert_eq!(p.character.height, tall);
        assert!(p.character.position.z > 4.0, "{}", p.character.position);
    }

    // A pillar 2 m behind her, its side 0.1 m off the line from her head
    // back to the eye: a ray along that line passes it by, the clearance's
    // rays to the frustum's corners don't (0x824BCDE8), and the eye stops
    // at its face, not inside it.
    #[test]
    fn the_camera_stops_in_front_of_a_pillar_beside_its_line() {
        let mut physics = ground();
        let pillar = CollisionShape::cuboid(Vec3::new(0.3, 3.0, 0.3));
        // Camera facing +z: the eye 4 m back along -z, the pillar's side
        // at x = 0.1.
        physics.add_static(
            StaticKey::Cell(2),
            &pillar,
            Vec3::new(0.4, 13.0, -2.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        let dt = 1.0 / 60.0;
        for _ in 0..usize::from(SETTLED) + 1 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.landed);
        p.pitch = 0.0;
        // A second's easing: there.
        p.camera(&physics, 1.0);
        let head = p.look_at();
        assert!(
            physics
                .cast_ray(head, Vec3::NEG_Z, p.foot_rig().1)
                .is_none(),
            "the ray passes beside it"
        );
        let eye = p.eye();
        assert!(eye.z > -1.71, "at its face: {eye}");
        assert!(eye.z < -1.0, "pulled in only to the pillar: {eye}");
    }

    #[test]
    fn put_down_she_lands_under_the_spot_not_on_the_roof_over_it() {
        // The ground at 10 m, a roof over it at 20 m.
        let mut physics = ground();
        let h = 5.0;
        let v = [
            Vec3::new(-h, 0.0, -h),
            Vec3::new(h, 0.0, -h),
            Vec3::new(h, 0.0, h),
            Vec3::new(-h, 0.0, h),
        ];
        let roof = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        physics.add_static(
            StaticKey::Cell(2),
            &roof,
            Vec3::new(0.0, 20.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let dt = 1.0 / 60.0;
        let land = |p: &mut Player, physics: &Physics| {
            for _ in 0..usize::from(SETTLED) {
                p.update(physics, Intent::default(), dt);
            }
            assert!(p.landed);
            p.character.position.y
        };
        // A spawn's x and z alone: the top of what is there.
        let mut p = Player::new(1.0, 1.0, 0.0, None);
        assert!((land(&mut p, &physics) - 20.0).abs() < 0.2);
        // Put down at the ground's height: the ground under the roof.
        p.drop_at(Vec3::new(1.0, 10.5, 1.0));
        assert!((land(&mut p, &physics) - 10.0).abs() < 0.2);
        // Nothing near under the spot: the top again.
        p.drop_at(Vec3::new(1.0, 200.0, 1.0));
        assert!((land(&mut p, &physics) - 20.0).abs() < 0.2);
        // Moved since she was put down: where she is now decides.
        p.drop_at(Vec3::new(1.0, 10.5, 1.0));
        p.character.position = Vec3::new(30.0, 0.0, 30.0);
        assert!((land(&mut p, &physics) - 10.0).abs() < 0.2);

        // On the roof, it is taken down (a state layer went) while the
        // next layer's models load: she stays up, though the ground is
        // there below, and lands on the floor they bring.
        p.drop_at(Vec3::new(1.0, 20.5, 1.0));
        assert!((land(&mut p, &physics) - 20.0).abs() < 0.2);
        physics.remove_static(StaticKey::Cell(2));
        physics.add_static(
            StaticKey::Cell(3),
            &roof,
            Vec3::new(0.0, 19.0, 0.0),
            Quat::IDENTITY,
        );
        physics.remove_static(StaticKey::Cell(3));
        physics.step(dt);
        p.floor_went();
        p.models_coming = true;
        for _ in 0..30 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(!p.landed);
        assert!((p.character.position.y - 20.0).abs() < 0.2, "she waited");
        physics.add_static(
            StaticKey::Cell(3),
            &roof,
            Vec3::new(0.0, 19.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(dt);
        p.models_coming = false;
        assert!((land(&mut p, &physics) - 19.0).abs() < 0.2);
    }

    #[test]
    fn model_turns_to_face_her_heading() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.facing = std::f32::consts::FRAC_PI_2;
        // Without a rig the model is taken to face +z.
        let forward = p.model_matrix().transform_vector3(Vec3::Z);
        assert!((forward - Vec3::X).length() < 1e-5, "{forward}");
        // Seated, she leans with the vehicle (here pitched nose down);
        // out of it, she stands up straight again.
        let tilted = Mat4::from_rotation_x(0.3) * Mat4::from_translation(Vec3::Y);
        p.seat_frame = Some(tilted);
        p.seated = true;
        p.driving = Some(0);
        assert_eq!(p.model_matrix(), tilted);
        p.driving = None;
        let up = p.model_matrix().transform_vector3(Vec3::Y);
        assert!((up - Vec3::Y).length() < 1e-5, "{up}");
    }

    /// A state table with the jump's rows, and a rifle whose take-offs
    /// are clips 7 and 8, launching just under 0.10 s in.
    fn jump_moves() -> Moves {
        use m2_assets::human_states::{Action, HumanStates, Stance, Transition};
        let action = |name: &str, to: &[[&str; 3]]| Action {
            name: name.to_owned(),
            transitions: to
                .iter()
                .map(|t| Transition {
                    message: t[0].to_owned(),
                    stance: t[1].to_owned(),
                    action: t[2].to_owned(),
                    unk_0x0c: 0,
                })
                .collect(),
            ..Action::default()
        };
        let rise = [
            ["JumpInAir", "Upright", "Jump"],
            ["Falling", "InAir", "Fall"],
        ];
        let states = HumanStates {
            unk_0x00: 5,
            stances: vec![
                Stance {
                    name: "Upright".to_owned(),
                    actions: vec![
                        action(
                            "Idle",
                            &[
                                ["JumpMoving", "Upright", "JumpTakeoffMoving"],
                                ["JumpStationary", "Upright", "JumpTakeoffStationary"],
                            ],
                        ),
                        action("JumpTakeoffMoving", &rise),
                        action("JumpTakeoffStationary", &rise),
                        action("Jump", &[]),
                    ],
                },
                Stance {
                    name: "InAir".to_owned(),
                    actions: vec![action("Fall", &[])],
                },
            ],
        };
        Moves {
            held: vec![crate::held::Held {
                class: m2_assets::animation_table::RIFLE,
                windup: [Some((7, 0.095)), Some((8, 0.095))],
                ..Default::default()
            }],
            states: Some(std::sync::Arc::new(states)),
            ..Moves::default()
        }
    }

    #[test]
    fn a_jump_winds_up_and_leaves_the_ground_on_the_clips_event() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        p.moves = jump_moves();
        // Pressed with the stick pushed: the moving take-off starts, and
        // she stays down.
        assert_eq!(p.jump_step(true, false, 1.0, 0.02), (Some(8), false));
        assert!(p.human.is("Upright", "JumpTakeoffMoving"));
        assert!(matches!(p.leap, Leap::Windup(..)));
        // A press in the take-off does nothing; four steps on (0.08 s) she
        // is still down, the fifth reaches the event and launches.
        for _ in 0..4 {
            assert_eq!(p.jump_step(true, false, 1.0, 0.02), (None, false));
        }
        assert_eq!(p.jump_step(false, false, 1.0, 0.02), (None, true));
        assert!(p.human.is("Upright", "Jump"));
    }

    /// The rows whose third word is `FALSE` hold her fire: the take-off,
    /// the air, the landing and the fall. Climbing out of the water, a
    /// seat and the water do not.
    #[test]
    fn a_jump_a_fall_and_a_landing_hold_her_fire() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        assert!(p.lets_fire());
        for leap in [
            Leap::Windup(0.0, 7, 0.1),
            Leap::Air(0.0),
            Leap::Land(0.0, 3),
        ] {
            p.leap = leap;
            assert!(!p.lets_fire(), "{leap:?}");
        }
        // Out of the water (`ExitSwim`).
        p.clips.swim_out = Some(3);
        assert!(p.lets_fire());
        // Off a bump she fires on; off a ledge she falls.
        p.leap = Leap::No;
        p.character.grounded = false;
        p.unsupported = on_foot::LEDGE_GRACE * 0.5;
        assert!(p.lets_fire());
        p.unsupported = on_foot::LEDGE_GRACE;
        assert!(!p.lets_fire());
        p.swim = Some(Swim {
            since: 0.0,
            stand: 1.8,
        });
        assert!(p.lets_fire());
        p.swim = None;
        p.driving = Some(0);
        assert!(p.lets_fire());
    }

    #[test]
    fn the_rise_starts_a_360_step_after_the_launch() {
        let mut rise = Some((0.0, 4, 5));
        assert_eq!(Player::rise_due(&mut rise, 1.0 / 60.0), None);
        assert_eq!(Player::rise_due(&mut rise, 1.0 / 60.0), Some((4, 5)));
        assert_eq!(Player::rise_due(&mut rise, 1.0 / 60.0), None, "once");
    }

    #[test]
    fn a_standing_jump_takes_the_stationary_take_off() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        p.moves = jump_moves();
        assert_eq!(p.jump_step(true, false, 0.2, 0.02), (Some(7), false));
        assert!(p.human.is("Upright", "JumpTakeoffStationary"));
        // The ground gone from under her in the take-off: no jump, she
        // falls (the table's `Falling` to `InAir` `Fall`).
        p.character.grounded = false;
        assert_eq!(p.jump_step(false, false, 0.2, 0.02), (None, false));
        assert_eq!(p.leap, Leap::Air(0.0));
        assert!(p.human.is("InAir", "Fall"));
    }

    /// She blinks from the start, flaps while her line plays, and a
    /// stagger shows Angry.
    #[test]
    fn her_face_blinks_talks_and_shows_anger() {
        use m2_engine::face_expression::{ANGRY, BLINK, FLAP};
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        assert!(p.face.plays(BLINK) && !p.face.plays(FLAP));
        p.speak(true);
        assert!(p.face.plays(FLAP));
        p.speak(false);
        let mut seed = 1u64;
        for _ in 0..30 {
            p.face.step(1.0 / 60.0, || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                (seed >> 40) as f32 / (1u64 << 24) as f32
            });
        }
        assert!(!p.face.plays(FLAP));
        p.character.grounded = true;
        let mut held = crate::held::Held {
            class: m2_assets::animation_table::RIFLE,
            ..Default::default()
        };
        held.staggers[m2_engine::stagger::Stagger::InPlace as usize]
            [m2_engine::stagger::Direction::Front as usize] = Some(11);
        p.moves = Moves {
            held: vec![held],
            ..Moves::default()
        };
        assert!(p.stagger(
            &m2_engine::stagger::Event {
                direction: Vec3::NEG_Z,
                direct: true,
                melee: true,
                key: None,
            },
            false
        ));
        assert!(p.face.plays(ANGRY));
    }

    /// A remark of hers flaps her mouth for the line's length and no
    /// longer; a line of no length does nothing.
    #[test]
    fn her_mouth_flaps_for_as_long_as_her_remark() {
        use m2_engine::face_expression::FLAP;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.speak_for(0.0);
        assert!(!p.face.plays(FLAP));
        p.speak_for(1.5);
        assert!(p.face.plays(FLAP));
        let mut seed = 7u64;
        let mut step = |p: &mut Player, frames: usize| {
            for _ in 0..frames {
                p.face.step(1.0 / 60.0, || {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (seed >> 40) as f32 / (1u64 << 24) as f32
                });
            }
        };
        // Talking a second in: the mouth moves.
        let mut moved = 0.0f32;
        for _ in 0..60 {
            step(&mut p, 1);
            moved = moved.max(p.face.weight(FLAP));
        }
        assert!(p.face.plays(FLAP) && moved > 0.5, "{moved}");
        // The line over (and its blend out): shut.
        step(&mut p, 60);
        assert!(!p.face.plays(FLAP));
        assert_eq!(p.face.weight(FLAP), 0.0);
    }

    /// A bash hands back to her gait when its clip ends (the 360's
    /// `Complete`), not a tenth of a second before: her rifle `MeleeBash`
    /// (0.87 s) is still hers at 0.80 s.
    #[test]
    fn an_action_plays_to_its_clips_end() {
        assert!(!action_done(0.80, 0.87));
        assert!(!action_done(0.86, 0.87));
        assert!(action_done(0.87, 0.87));
    }

    /// The human state table's rows a blast's stagger is looked up in:
    /// `StaggerLong` from standing, firing and reloading, and actions
    /// without it.
    fn stagger_states() -> m2_assets::human_states::HumanStates {
        use m2_assets::human_states::{Action, HumanStates, Stance, Transition};
        let action = |name: &str, to: Option<(&str, &str)>| Action {
            name: name.to_owned(),
            flag_0x21: true,
            transitions: to
                .into_iter()
                .map(|(message, action)| Transition {
                    message: message.to_owned(),
                    stance: "Upright".to_owned(),
                    action: action.to_owned(),
                    unk_0x0c: 0,
                })
                .collect(),
            ..Action::default()
        };
        let long = Some(("StaggerLong", "StaggerLong"));
        HumanStates {
            stances: vec![Stance {
                name: "Upright".to_owned(),
                actions: vec![
                    action("Idle", long),
                    action("ReloadIdle", long),
                    action("StaggerLong", None),
                    action("GrabGrenade", None),
                    action("HoldGrenade", Some(("StaggerLong", "ThrowGrenadeIdle"))),
                    action("ThrowGrenadeIdle", None),
                    action("MeleeBash", None),
                    action("EquipRightIdle", None),
                    action("JumpLandStationary", None),
                ],
            }],
            ..HumanStates::default()
        }
    }

    /// Her on the floor, with standing, walking and raised-gun clips and a
    /// `StaggerLong` clip for each direction (the last four), whose root
    /// goes 1.7 m back. Clip 3 is a reload's.
    pub(crate) fn stagger_scene() -> (Physics, Player) {
        use m2_assets::Transform;
        use m2_assets::animation::Clip;
        let skeleton = m2_engine::Skeleton {
            name_hashes: vec![10],
            parents: vec![None],
            rest: vec![m2_engine::anim::Local {
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            }],
            inverse_bind: vec![m2_math::glam::Mat4::IDENTITY],
        };
        let clip = |hash, seconds: f32, back: f32| {
            let at = |z: f32| {
                vec![Transform {
                    translation: Vec3::new(0.0, 0.0, z).into(),
                    ..Transform::default()
                }]
            };
            let c = Clip::from_frames(seconds, vec![10], &[at(0.0), at(-back)]);
            m2_engine::BoundClip::bind(hash, c, &skeleton).expect("binds")
        };
        let mut rig = crate::npc::tests::rig();
        rig.clips = std::sync::Arc::new(vec![
            clip(1, 0.8, 0.0),
            clip(2, 0.8, 0.0),
            clip(3, 0.8, 0.0),
            clip(4, 2.0, 0.0),
            clip(5, 0.934, 1.7),
            clip(6, 1.068, 1.7),
            clip(7, 1.034, 1.7),
            clip(8, 1.168, 1.7),
        ]);
        rig.skeleton = std::sync::Arc::new(skeleton);
        rig.layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&[true]),
        ));
        rig.locomotion = Some(m2_engine::Locomotion {
            clips: [
                (Gait::Idle, 0),
                (Gait::Walk, 1),
                (Gait::Run, 1),
                (Gait::Sprint, 1),
            ]
            .into(),
            forward: Vec2::Y,
        });
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.model = Some((crate::npc::tests::empty_model(), rig));
        p.moves = crate::held::tests::moves();
        p.moves.states = Some(std::sync::Arc::new(stagger_states()));
        let long = m2_engine::stagger::Stagger::Long as usize;
        let h = &mut p.moves.held[0];
        h.staggers[long] = [Some(4), Some(5), Some(6), Some(7)];
        h.staggers_driven[long] = [m2_assets::animation_table::Driven::ClipFalling; 4];
        h.upright = [Gait::Idle, Gait::Walk, Gait::Run, Gait::Sprint]
            .map(|g| (g, false, 2))
            .into();
        let physics = ground();
        for _ in 0..usize::from(SETTLED) + 30 {
            p.update(&physics, Intent::default(), 1.0 / 60.0);
        }
        assert!(p.character.grounded);
        (physics, p)
    }

    /// A grenade's blast travelling `way`.
    pub(crate) fn blast(way: Vec3) -> m2_engine::stagger::Event {
        m2_engine::stagger::Event {
            direction: way,
            direct: false,
            melee: false,
            key: Some(m2_engine::stagger::EXPLOSION),
        }
    }

    /// What her body plays: the clip, and the one over her upper body.
    fn plays(p: &Player) -> (Option<usize>, Option<usize>) {
        let a = &p.model.as_ref().unwrap().1.animator;
        (a.current().map(|c| c.0), a.upper())
    }

    /// A blast's stagger is on her body from the step it starts to the
    /// clip's end, whatever she was at: standing, walking, her gun up, or
    /// reloading, for each direction; her body goes as far as its root,
    /// then her gait is back. The starting step went on into the gaits,
    /// which put the pose she had back over the clip, so she slid along in
    /// it.
    #[test]
    fn a_blasts_stagger_plays_to_its_end_whatever_she_was_at() {
        let dt = 1.0 / 60.0;
        for (what, walks, fires, reloads) in [
            ("standing", false, false, false),
            ("walking", true, false, false),
            ("standing, gun up", false, true, false),
            ("walking, gun up", true, true, false),
            ("reloading", false, false, true),
        ] {
            for (way, clip) in [
                (Vec3::NEG_Z, 4),
                (Vec3::Z, 5),
                (Vec3::NEG_X, 6),
                (Vec3::X, 7),
            ] {
                let (physics, mut p) = stagger_scene();
                let intent = Intent {
                    movement: if walks { Vec2::Y } else { Vec2::ZERO },
                    ..Intent::default()
                };
                p.firing = fires;
                for _ in 0..30 {
                    p.update(&physics, intent, dt);
                }
                let before = plays(&p).0;
                assert!(before.is_some_and(|c| c < 3), "{what}: {before:?}");
                assert_eq!(p.gun_up, fires, "{what}");
                if reloads {
                    p.reloading = Some((3, 0.1));
                    p.update(&physics, intent, dt);
                    assert_eq!(plays(&p).1, Some(3));
                }
                p.facing = 0.0;
                let from = p.character.position;
                assert!(p.stagger(&blast(way), false), "{what} {way}");
                let length = p.model.as_ref().unwrap().1.clips[clip].info.duration;
                let (mut steps, mut reached) = (0, 0.0);
                loop {
                    p.update(&physics, intent, dt);
                    if p.driven.is_none() {
                        break;
                    }
                    steps += 1;
                    assert_eq!(plays(&p), (Some(clip), None), "{what} {way}, step {steps}");
                    let at = p.model.as_ref().unwrap().1.animator.current().unwrap().1;
                    assert!(at > reached, "{what} {way}: it plays on");
                    reached = at;
                    assert!(steps < 120, "it ends");
                }
                assert!(length - reached < 2.0 * dt, "{what} {way}: {reached}");
                assert_eq!(plays(&p).0, Some(clip), "{what} {way}: its last frame");
                let slid = (p.character.position - from).with_y(0.0).length();
                assert!((slid - 1.7).abs() < 0.15, "{what} {way}: slid {slid}");
                p.update(&physics, intent, dt);
                // A gun that was up was lowered by the stagger; the trigger
                // still held raises it again.
                assert_eq!(plays(&p).0, before, "{what} {way}: her gait again");
                assert_eq!(p.reloading, None);
            }
        }
    }

    /// Sliding to a stop when the blast comes, the slide is over with the
    /// stagger it leads to: once that ends she stands in her idle where it
    /// left her, neither held in the slide's clip nor sliding on.
    #[test]
    fn a_slide_to_a_stop_ends_with_the_stagger() {
        let dt = 1.0 / 60.0;
        let (physics, mut p) = stagger_scene();
        p.moves.held[0].run_stop = Some(3);
        let run = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..60 {
            p.update(&physics, run, dt);
        }
        for _ in 0..3 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.stopping.is_some() && p.run_stop.sliding.is_some());
        assert!(p.stagger(&blast(Vec3::NEG_Z), false));
        p.update(&physics, Intent::default(), dt);
        while p.driven.is_some() {
            p.update(&physics, Intent::default(), dt);
        }
        let at = p.character.position;
        for _ in 0..5 {
            p.update(&physics, Intent::default(), dt);
        }
        assert_eq!(plays(&p), (Some(0), None));
        let on = p.character.position.distance(at);
        assert!(on < 0.02, "slid on {on}");
    }

    /// Shuffling round after her aim, gun up, when the blast comes: the
    /// shuffle is over, neither on her body in the stagger's place nor
    /// waiting for its end.
    #[test]
    fn a_shuffle_round_ends_with_the_stagger() {
        let dt = 1.0 / 60.0;
        let (physics, mut p) = stagger_scene();
        p.moves.held[0].upright_shuffle = [Some(3); 2];
        p.firing = true;
        for _ in 0..30 {
            p.update(&physics, Intent::default(), dt);
        }
        p.yaw = p.facing + 1.5;
        for _ in 0..3 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.shuffle.is_some());
        assert_eq!(plays(&p).0, Some(3));
        let from = -Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
        assert!(p.stagger(&blast(from), false));
        p.update(&physics, Intent::default(), dt);
        assert_eq!(plays(&p), (Some(4), None));
        assert!(p.shuffle.is_none());
    }

    /// The stagger lowers a raised gun: the trigger let go, she stands with
    /// it down afterwards, though it would still be up by its own clock.
    #[test]
    fn the_stagger_lowers_a_raised_gun() {
        let dt = 1.0 / 60.0;
        let (physics, mut p) = stagger_scene();
        p.firing = true;
        for _ in 0..30 {
            p.update(&physics, Intent::default(), dt);
        }
        p.firing = false;
        p.update(&physics, Intent::default(), dt);
        assert!(p.gun_up, "up by its clock");
        assert!(p.stagger(&blast(Vec3::Z), false));
        p.update(&physics, Intent::default(), dt);
        assert!(!p.gun_up);
        while p.driven.is_some() {
            p.update(&physics, Intent::default(), dt);
        }
        p.update(&physics, Intent::default(), dt);
        assert!(!p.gun_up);
        assert_eq!(plays(&p).0, Some(0), "her gun down");
    }

    /// A clip the carry has her play is no stagger: it keeps no weapon from
    /// her ([`Player::staggers_long`]). A blast does not stagger her out of
    /// it (no `Carrying` action has a stagger to go to).
    #[test]
    fn a_carrys_clip_is_not_a_stagger() {
        let (_, mut p) = stagger_scene();
        assert!(p.start_driven(Some(3), false));
        assert!(!p.staggers_long());
        assert!(!p.stagger(&blast(Vec3::Z), false));
        assert!(!p.staggers_long());
        let (_, mut p) = stagger_scene();
        assert!(p.stagger(&blast(Vec3::Z), false));
        assert!(p.staggers_long(), "from the blast on");
    }

    /// The state table leads to `StaggerLong` from standing and reloading;
    /// from a grab, a throw, a bash, a weapon change or a landing it does
    /// not, nor from `StaggerLong` itself: a second blast neither moves
    /// her nor starts the clip again. The time since the stagger began
    /// runs on through it, so the next blast after it staggers her at
    /// once.
    #[test]
    fn a_blast_staggers_her_only_from_actions_that_lead_to_it() {
        let dt = 1.0 / 60.0;
        type Doing = fn(&mut Player);
        let cases: [(&str, Doing); 5] = [
            ("grab", |p| p.grabbing = Some(0.1)),
            ("throw", |p| p.throwing = Some(0.1)),
            ("bash", |p| {
                p.bashing = Some(Bash {
                    time: 0.1,
                    clip: 3,
                    low: false,
                    layered: true,
                    moves: true,
                });
            }),
            ("weapon change", |p| {
                p.switching = Some(Switch::new(
                    &p.moves,
                    InHand::default(),
                    InHand::NOTHING,
                    false,
                ));
            }),
            ("landing", |p| {
                p.leap = Leap::Land(0.1, 3);
                p.human.action = "JumpLandStationary".to_owned();
            }),
        ];
        for (what, at_it) in cases {
            let (_, mut p) = stagger_scene();
            at_it(&mut p);
            assert!(!p.stagger(&blast(Vec3::Z), false), "{what}");
            assert_eq!(p.stagger_pending, None, "{what}");
        }
        let (physics, mut p) = stagger_scene();
        assert!(p.stagger(&blast(Vec3::Z), false));
        for _ in 0..30 {
            p.update(&physics, Intent::default(), dt);
        }
        let (now, facing) = (p.driven, p.facing);
        assert!(now.is_some());
        assert!(!p.stagger(&blast(Vec3::X), false), "in one already");
        assert_eq!((p.driven, p.facing, p.stagger_pending), (now, facing, None));
        while p.driven.is_some() {
            p.update(&physics, Intent::default(), dt);
        }
        // Again the moment it is over: from the clip's start, though it is
        // the clip last played.
        assert!(p.stagger(&blast(Vec3::Z), false));
        p.update(&physics, Intent::default(), dt);
        let (clip, at) = p.model.as_ref().unwrap().1.animator.current().unwrap();
        assert!(clip == 5 && at < 0.1, "{clip} at {at}");
    }

    #[test]
    fn she_staggers_by_a_bash_and_a_blast_but_not_a_bullet() {
        use m2_engine::stagger::{Direction, EXPLOSION, Event, Stagger};
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        let mut held = crate::held::Held {
            class: m2_assets::animation_table::RIFLE,
            ..Default::default()
        };
        held.staggers[Stagger::InPlace as usize][Direction::Front as usize] = Some(11);
        held.staggers[Stagger::Long as usize][Direction::Back as usize] = Some(12);
        p.moves = Moves {
            held: vec![held],
            ..Moves::default()
        };
        let hit = |direction, direct, melee, key| Event {
            direction,
            direct,
            melee,
            key,
        };
        // Facing +z: a bullet does nothing, a bash from ahead staggers.
        assert!(!p.stagger(&hit(Vec3::NEG_Z, true, false, None), false));
        p.facing = 0.3;
        assert!(p.stagger(&hit(Vec3::NEG_Z, true, true, None), false));
        assert_eq!(
            p.stagger_pending,
            Some((
                11,
                m2_engine::blend::action::STAGGER_IN_PLACE,
                m2_assets::animation_table::Driven::No
            ))
        );
        // A bash travelling -z from ahead: she is turned to face where
        // it came from, +z (heading 0).
        assert!(p.facing.abs() < 1e-5, "{}", p.facing);
        // Not again within a quarter of a second.
        p.since_stagger = Some(0.1);
        assert!(!p.stagger(&hit(Vec3::NEG_Z, true, true, None), false));
        // A blast behind her: the long one. Without its clip, nothing.
        p.since_stagger = Some(2.0);
        assert!(p.stagger(&hit(Vec3::Z, false, false, Some(EXPLOSION)), false));
        assert_eq!(p.stagger_pending.map(|s| s.0), Some(12));
        p.since_stagger = Some(2.0);
        assert!(!p.stagger(&hit(Vec3::X, false, false, Some(EXPLOSION)), false));
        // Invincible (`Object.GetInvincible`, 0x8228CB80): none, even
        // to a bash.
        p.since_stagger = Some(2.0);
        assert!(!p.stagger(&hit(Vec3::NEG_Z, true, true, None), true));
        assert!(!p.stagger(&hit(Vec3::Z, false, false, Some(EXPLOSION)), true));
        // Aimed in (`Crouched`): a blast gives her none, a bash still does.
        p.aiming = true;
        assert!(!p.stagger(&hit(Vec3::Z, false, false, Some(EXPLOSION)), false));
        assert!(p.stagger(&hit(Vec3::NEG_Z, true, true, None), false));
        p.aiming = false;
        // In the air, never.
        p.since_stagger = Some(2.0);
        p.character.grounded = false;
        assert!(!p.stagger(&hit(Vec3::NEG_Z, true, true, None), false));
    }

    #[test]
    fn without_the_state_table_she_jumps_on_the_press() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        assert_eq!(p.jump_step(true, false, 1.0, 0.02), (None, true));
        // With the table but no take-off clip for what she holds, too.
        let mut q = Player::new(0.0, 0.0, 0.0, None);
        q.character.grounded = true;
        q.moves = jump_moves();
        q.moves.held[0].windup = [None, None];
        assert_eq!(q.jump_step(true, false, 1.0, 0.02), (None, true));
        // The take-off is picked by the press's message, not her speed: a
        // full push is `JumpMoving`, half a push (0.25 squared, under
        // 0.5625) `JumpStationary`.
        assert!(p.jump_moving && q.jump_moving);
        let mut r = Player::new(0.0, 0.0, 0.0, None);
        r.character.grounded = true;
        r.jump_step(true, false, 0.25, 0.02);
        assert!(!r.jump_moving);
    }

    #[test]
    fn a_jump_lands_only_after_leaving_the_ground() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        // Launched by a take-off while the capsule still touches: not
        // left yet; a launch (thrown, fallen off) has.
        p.character.grounded = true;
        p.leap = Leap::Air(0.0);
        p.left_ground = !p.character.grounded;
        assert!(!p.left_ground);
        p.launch(Vec3::ZERO, Vec3::Y);
        assert!(p.left_ground);
    }

    /// A jump whose rise something over her stops at once never leaves the
    /// ground: she is in the air state a step on all the same, and lands.
    /// Before, the jump never ended: no more jumps, no landing, and no
    /// support menu (VzaCon001, 1,400 s of it).
    #[test]
    fn a_jump_held_down_is_in_the_air_a_step_on() {
        let step = m2_engine::physics::HOLD_STEP;
        assert!(in_the_air(false, 0.0));
        assert!(!in_the_air(true, step * 0.5));
        assert!(in_the_air(true, step));
    }

    /// With a grenade grabbed, held or thrown the jump button does nothing,
    /// then or after; a press kept from a landing goes too.
    #[test]
    fn no_jump_with_a_grenade_in_hand() {
        for (grabbing, throwing) in [(Some(0.1), None), (None, Some(0.1))] {
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.character.grounded = true;
            p.jump_queued = true;
            (p.grabbing, p.throwing) = (grabbing, throwing);
            assert_eq!(p.jump_step(true, false, 1.0, 0.02), (None, false));
            assert_eq!(p.leap, Leap::No);
            (p.grabbing, p.throwing) = (None, None);
            assert!(!p.takes_off(false, false), "the press is not kept");
            assert!(p.takes_off(true, false), "a new one jumps");
        }
    }

    #[test]
    fn a_spammed_jump_waits_for_the_last_landing() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.grounded = true;
        assert!(p.takes_off(true, false), "on her feet she jumps");
        // Still touching the ground just after take-off: no second launch.
        p.leap = Leap::Air(0.08);
        assert!(!p.takes_off(true, false));
        // Landing: the press waits for the landing's end, then she goes.
        p.leap = Leap::Land(0.0, 0);
        assert!(!p.takes_off(true, false));
        assert!(!p.takes_off(false, false));
        p.leap = Leap::No;
        assert!(p.takes_off(false, false), "the kept press jumps");
        assert!(!p.takes_off(false, false), "once");
        // Bashing or in the air off the ground, never.
        assert!(!p.takes_off(true, true));
        p.character.grounded = false;
        assert!(!p.takes_off(true, false));
    }

    #[test]
    fn a_bash_with_the_rows_partitions_leaves_her_legs_to_the_locomotion() {
        let rig = crate::npc::tests::rig();
        let n = rig.skeleton.name_hashes.len();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.clips.bash = Some((1, 0.3));
        p.model = Some((crate::npc::tests::empty_model(), rig.clone()));
        // Whole-body (no partitions): the bash replaces what plays.
        assert_eq!(p.start_bash(false), Some(0.3));
        let current = |p: &Player| p.model.as_ref().unwrap().1.animator.current();
        assert_eq!(current(&p).map(|c| c.0), Some(1));
        assert_eq!(p.bashing.map(|b| b.layered), Some(false));
        // With the `Upright` `MeleeBash` row's partitions it doesn't: the
        // locomotion keeps playing under it.
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.clips.bash = Some((1, 0.3));
        p.moves.bash_layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&vec![true; n]),
        ));
        p.model = Some((crate::npc::tests::empty_model(), rig));
        let before = current(&p);
        assert_eq!(p.start_bash(false), Some(0.3));
        assert_eq!(current(&p), before);
        assert_eq!(p.bashing.map(|b| b.layered), Some(true));
    }

    #[test]
    fn she_moves_through_a_high_bash_and_stands_for_a_low_one() {
        use m2_assets::human_states::{Action, HumanStates, Stance};
        let action = |name: &str, moves: bool| Action {
            name: name.to_owned(),
            flag_0x21: moves,
            ..Action::default()
        };
        let states = HumanStates {
            stances: vec![Stance {
                name: "Upright".to_owned(),
                actions: vec![action("MeleeBash", true), action("MeleeBashLow", false)],
            }],
            ..HumanStates::default()
        };
        let rig = crate::npc::tests::rig();
        let n = rig.skeleton.name_hashes.len();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.clips.bash = Some((1, 0.3));
        p.clips.bash_low = Some((1, 0.3));
        p.moves.states = Some(std::sync::Arc::new(states));
        p.moves.bash_layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&vec![true; n]),
        ));
        p.model = Some((crate::npc::tests::empty_model(), rig));
        p.start_bash(false);
        let b = p.bashing.unwrap();
        assert!(b.moves && b.layered);
        p.bashing = None;
        p.start_bash(true);
        let b = p.bashing.unwrap();
        assert!(!b.moves && !b.layered);
    }

    #[test]
    fn aimed_in_the_crouch_she_grabs_with_the_crouched_rows_clips() {
        let mut moves = crate::held::tests::moves();
        moves.grab_layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&[true]),
        ));
        let class = InHand::default().class;
        let h = moves.held.iter_mut().find(|h| h.class == class).unwrap();
        h.grab = [Some(1), Some(3)];
        h.hold = [Some(2), Some(4)];
        h.crouch = vec![(Gait::Idle, false, 9)];
        assert_eq!(
            grab_clips_of(&moves, class, false).map(|c| (c.0, c.1)),
            Some((1, 2))
        );
        assert_eq!(
            grab_clips_of(&moves, class, true).map(|c| (c.0, c.1)),
            Some((3, 4))
        );
        // Without the crouched rows' clips, the upright ones.
        let h = moves.held.iter_mut().find(|h| h.class == class).unwrap();
        h.grab[1] = None;
        assert_eq!(
            grab_clips_of(&moves, class, true).map(|c| (c.0, c.1)),
            Some((1, 2))
        );
    }

    #[test]
    fn a_grenade_in_hand_goes_once_the_grab_is_over_and_the_button_is_up() {
        // Let go during the grab: it waits for the grab's end.
        assert!(!grab_goes(0.2, 0.5, false));
        // Still held past the grab: she holds it ready.
        assert!(!grab_goes(2.0, 0.5, true));
        // Let go after it: it goes.
        assert!(grab_goes(0.5, 0.5, false));
        // Without the clips the throw goes at the press, as before.
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.model = Some((crate::npc::tests::empty_model(), crate::npc::tests::rig()));
        p.moves = crate::held::tests::moves();
        assert!(!p.start_grab());
        assert_eq!(p.grab_step(false), None);
    }

    #[test]
    fn setting_off_the_c4_plays_over_her_upper_body_by_its_row() {
        let rig = crate::npc::tests::rig();
        let n = rig.skeleton.name_hashes.len();
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.model = Some((crate::npc::tests::empty_model(), rig));
        p.moves = crate::held::tests::moves();
        p.shown = InHand::default();
        // No row partitions: nothing plays.
        assert!(!p.start_detonate());
        p.moves.detonate_layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&vec![true; n]),
        ));
        // The class held gets a detonate clip.
        let class = p.shown.class;
        let held = p.moves.held.iter_mut().find(|h| h.class == class);
        held.expect("a rifle's moves").detonate = Some(2);
        assert!(p.start_detonate());
        assert_eq!(p.detonating, Some((2, 0.0)));
        // Not while a throw is out.
        p.detonating = None;
        p.throwing = Some(0.1);
        assert!(!p.start_detonate());
    }

    /// Gives her a body with a grab clip, half a second long, that puts the
    /// grenade in her hand on its first step, and a hold clip.
    pub(crate) fn give_grab(p: &mut Player) {
        use m2_assets::animation::{Clip, Event};
        let mut rig = crate::npc::tests::rig();
        let skeleton = m2_engine::Skeleton {
            name_hashes: vec![10],
            parents: vec![None],
            rest: vec![m2_engine::anim::Local {
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            }],
            inverse_bind: vec![m2_math::glam::Mat4::IDENTITY],
        };
        let clip = |hash, event: &str, time| {
            let frame = vec![m2_assets::Transform::default()];
            let mut c = Clip::from_frames(0.5, vec![10], &[frame.clone(), frame]);
            c.events.push(Event {
                time,
                name: event.to_owned(),
                category: String::new(),
            });
            m2_engine::BoundClip::bind(hash, c, &skeleton).expect("binds")
        };
        rig.clips = std::sync::Arc::new(vec![
            clip(1, "idle", 0.4),
            clip(2, "createexplosiveprop", 0.01),
            clip(3, "hold", 0.4),
        ]);
        rig.skeleton = std::sync::Arc::new(skeleton);
        p.model = Some((crate::npc::tests::empty_model(), rig));
        p.moves = crate::held::tests::moves();
        p.moves.grab_layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&[true]),
        ));
        p.moves.held[0].grab = [Some(1), None];
        p.moves.held[0].hold = [Some(2), None];
    }

    /// A grab's `createexplosiveprop` is 0.01 s in, before the first step
    /// ends: met on that step, it puts the grenade in her hand.
    #[test]
    fn a_grabs_first_event_is_met_on_its_first_step() {
        let physics = ground();
        let dt = 1.0 / 60.0;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        give_grab(&mut p);
        for _ in 0..usize::from(SETTLED) + 1 {
            p.update(&physics, Intent::default(), dt);
        }
        let heard = |p: &Player| {
            let (_, rig) = p.model.as_ref().unwrap();
            rig.posted.iter().any(|e| e == "createexplosiveprop")
        };
        assert!(!heard(&p));
        assert!(p.start_grab());
        p.update(&physics, Intent::default(), dt);
        assert!(heard(&p));
        // Holding it ready she does not go into the second idle; standing
        // with her hands free she does, 3 s on, and walks out of it.
        use m2_engine::stand_idle::Standing;
        p.moves.held[0].settled = Some(0);
        for _ in 0..240 {
            p.update(&physics, Intent::default(), dt);
        }
        assert!(p.grabbing.is_some());
        assert_eq!(p.standing(), Standing::Idle);
        p.grabbing = None;
        for _ in 0..240 {
            p.update(&physics, Intent::default(), dt);
        }
        assert_eq!(p.standing(), Standing::Settled);
        let walk = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        let from = p.character.position;
        for _ in 0..60 {
            p.update(&physics, walk, dt);
        }
        assert_eq!(p.standing(), Standing::Idle);
        assert!(p.character.position.distance(from) > 1.0);
    }

    #[test]
    fn with_her_weapons_away_she_takes_her_unarmed_moves() {
        use m2_assets::animation_table::{RIFLE, UNARMED};
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.model = Some((crate::npc::tests::empty_model(), crate::npc::tests::rig()));
        p.moves = crate::held::tests::moves();
        p.moves.held.push(crate::held::Held {
            class: UNARMED,
            run_stop: Some(8),
            ..Default::default()
        });
        p.hold_class(InHand::NOTHING);
        assert_eq!(p.shown.class, UNARMED);
        // No gun to point, so no grip on a barrel.
        assert!(!p.model.as_ref().unwrap().1.barrel);
        let stop = |p: &Player| p.moves.of(posed_class(p.shown.class)).unwrap().run_stop;
        assert_eq!(stop(&p), Some(8));
        p.hold_class(InHand::default());
        assert_eq!(p.shown.class, RIFLE);
        assert!(p.model.as_ref().unwrap().1.barrel);
        assert_eq!(stop(&p), None);
        // A launcher poses as the rifle, nothing as itself.
        assert_eq!(posed_class(m2_assets::name_hash("rocket")), RIFLE);
        assert_eq!(posed_class(UNARMED), UNARMED);
    }

    #[test]
    fn getting_in_leaves_her_aim_and_carry_behind() {
        let mut rig = crate::npc::tests::rig();
        rig.animator.set_upper(Some((
            0,
            std::sync::Arc::new(m2_engine::partition::Layering::from_mask(&[true])),
        )));
        rig.aim = Some(Vec3::X);
        rig.two_handed = true;
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.model = Some((crate::npc::tests::empty_model(), rig));
        p.throwing = Some(0.2);
        p.off_foot();
        let (_, rig) = p.model.as_ref().unwrap();
        assert_eq!(rig.animator.upper(), None);
        assert_eq!((rig.aim, rig.two_handed), (None, false));
        assert_eq!((p.throwing, p.bashing, p.leap), (None, None, Leap::No));
    }
}
