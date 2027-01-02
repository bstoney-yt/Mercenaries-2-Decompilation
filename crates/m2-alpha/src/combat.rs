//! Fighting: the rifle, the RPG and grenades, soldiers shooting back,
//! explosions that wreck vehicles, and the player going down.
//!
//! Everyone carries the game's AK-47 in the right hand, held the way the
//! game's two-handed aim clip holds it, as in the browser viewer. The
//! weapons, clips and sounds are the game's; THE RULES ARE INVENTED, not
//! the game's: damage, fire rates, accuracy, blast radius and health are
//! guesses.

use std::sync::atomic::{AtomicBool, Ordering};

use m2_engine::durability::BurnDown;
use m2_engine::tuning::DamageTable;
use m2_engine::weapons::{
    AimWander, Ammo, Blast, BlastPart, Feel, Flight, OwnDamage, Throwable, WeaponSpec,
};
use m2_engine::{GpuModel, Physics, Skeleton, StateFx, StaticKey, VehicleId};
use m2_math::glam::{Mat4, Quat, Vec3};

use crate::npc::People;
use crate::player::Player;
use crate::scene::{ParkedVehicle, Rig};

/// Skeleton nodes the rifle is held between.
const RIGHT_HAND: u32 = 0xd34f_7713;
const LEFT_HAND: u32 = 0xeb6f_1b2d;
/// The weapon attach points under the hands, in the palms
/// (`Bone_Attach_RHand`, `bone_attach_lhand`): where a weapon's grip goes.
const RIGHT_ATTACH: u32 = 0xf450_ed0d;
const LEFT_ATTACH: u32 = 0xfa76_1573;
/// The attach points high on her back, right and left
/// (`Bone_Attach_BackRight`, `Bone_Attach_BackLeft`): where the weapons
/// she carries but doesn't hold hang.
const BACK_ATTACH: [u32; 2] = [0x3846_cb35, 0xdf2d_0826];
/// Her lower spine and her neck (`Bone_Spine1`, `Bone_Neck`): which way
/// her back runs as she is posed. (The attach points, behind her spine,
/// made a back leaning back 26 degrees, round 98: the weapons hung down
/// and forward, by her side.)
const SPINE: u32 = 0x5ca4_9bd8;
const NECK: u32 = 0xc187_105b;
/// A slung weapon hangs down her back, flat against it, as the PC video's
/// carbine does (round 97: nearly straight down, a little right of her
/// spine, from her shoulders to her hips): along its length, its middle
/// this far (metres) below the attach point and this far behind it,
/// leaning off straight down by this much (the tangent; its lower end
/// toward her left hip). Round 99 hung them along the line from the grip
/// to the muzzle, which runs well off the RPG's and the launcher's
/// length: they lay 25 to 30 degrees across her back, down to her shin
/// and thigh. Invented.
const SLUNG_DROP: f32 = 0.12;
const SLUNG_GAP: f32 = 0.07;
const SLUNG_LEAN: f32 = 0.14;
/// And its top no higher than this far above the attach point (about the
/// base of her neck), lowered as far as that takes, unless that would
/// take its bottom lower than this far below the point (just past her
/// knees): round 100 had the RPG's top 0.3 m over her head and the
/// launcher's stock in her hair, where the PC video has them end about
/// her shoulders.
const SLUNG_TOP: f32 = 0.16;
const SLUNG_FLOOR: f32 = 1.0;

/// How a weapon hangs on her back ([`slung_at`]): muzzle down or up, how
/// far its lower end leans toward her left (the tangent), how far its
/// middle hangs below the attach point and how high its top may reach
/// above it (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hang {
    muzzle_up: bool,
    lean: f32,
    drop: f32,
    top: f32,
}

/// The carbine's and the RPG's: down her back ([`SLUNG_LEAN`],
/// [`SLUNG_TOP`]).
pub const HANG_DOWN: Hang = Hang {
    muzzle_up: false,
    lean: SLUNG_LEAN,
    drop: SLUNG_DROP,
    top: SLUNG_TOP,
};
/// The grenade launcher's, as the PC video has it (frame pc460): muzzle
/// up behind her right shoulder, 0.15-0.2 m above it, across her back to
/// its stock at her left hip, 25-30 degrees off straight up; ours hung
/// muzzle down. Round 103 had it as laid out but about 35 degrees off
/// (her posed back adds some), its muzzle at her ear where the video's
/// is near the top of her head: so the lean is less than the video's
/// angle and the top higher. Round 105 had the angle right (27 degrees)
/// but the muzzle still 0.13 m under the top of her head, so it hangs
/// that much higher. Fitted by eye.
const HANG_LAUNCHER: Hang = Hang {
    muzzle_up: true,
    lean: 0.4,
    drop: SLUNG_DROP - 0.13,
    top: 0.55,
};

/// Weapons drawn on the right hand's attach node turned as the node is
/// posed (the default: the grip sits in her palm, round 78), rather than
/// the hold worked out from the hands (`--grip hands`).
static ATTACH_FRAME: AtomicBool = AtomicBool::new(true);

pub fn use_attach_frame(on: bool) {
    ATTACH_FRAME.store(on, Ordering::Relaxed);
}
/// How high over her feet the soldiers' threat point is, metres (where
/// they aim).
pub const TARGET_HEIGHT: f32 = 1.2;
/// Muzzle marker node of the weapon models.
pub const MUZZLE: u32 = 0xb148_6ef3;
/// The node spent cases fly from, `hp_shelleject`: every gun template's
/// `ShellEjectHardpoint` but the covert pistol's (found on 77 of the 86
/// guns' models, round 19).
pub const EJECT: u32 = 0x3d10_6439;

/// Where a mounted gun of model `model` firing from `from` along `dir`
/// throws its cases: as far behind its muzzle as its model's case node
/// lies from its muzzle node, where the arsenal holds that model (the
/// side and height of the node are not kept), turned as that node is with
/// the gun laid along `dir`; else none.
fn case_behind(arsenal: &Arsenal, model: Option<u32>, from: Vec3, dir: Vec3) -> Option<Case> {
    let w = arsenal.by_model.get(&model?)?;
    let eject = w.eject?;
    Some(Case {
        at: from - dir * w.muzzle.distance(eject.at),
        turn: fx_turn(dir)? * eject.turn,
    })
}

/// Where a gun throws its spent cases, and the turn of the node it throws
/// them from ([`EJECT`]): the case effects fly along its +Y (from samples).
///
/// From the 360 code: a shot (0x82283A10) reads the node's whole place in
/// the world (0x8241E538) and spawns the weapon's `ShellEjectTemplate` with
/// it, turn and all (0x82409B38); the `MuzzleFlashTemplate` at the muzzle
/// the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Case {
    pub at: Vec3,
    pub turn: Quat,
}

impl Case {
    /// This one, in the model's space, with the model placed by `m`.
    fn placed(self, m: Mat4) -> Self {
        let (_, turn, _) = m.to_scale_rotation_translation();
        Self {
            at: m.transform_point3(self.at),
            turn: turn * self.turn,
        }
    }
}

/// The node of a launcher's model its loaded round hangs under: the RPG's
/// rocket is a part of its own beneath it.
///
/// From the 360 code: a model state's `CreateObject` (0x82230030) makes
/// an object at a bone and, when the bone is missing and is this one,
/// starts nothing; in the data the RPG's model (`global_weapon_rpg`)
/// carries its rocket on a node under it.
pub const ROUND_HARDPOINT: u32 = 0x15c0_2da4;

/// Per node of `model`, whether it is its loaded round: the nodes beneath
/// [`ROUND_HARDPOINT`]. Empty when it has none.
pub fn round_nodes(model: &m2_assets::model::Model) -> Vec<bool> {
    let nodes: Vec<_> = model
        .nodes
        .iter()
        .map(|n| (n.name_hash, n.parent.map(usize::from)))
        .collect();
    beneath(&nodes, ROUND_HARDPOINT)
}

/// Per node of `nodes` (name hash, parent), whether one above it is named
/// `hash`; empty when none is.
fn beneath(nodes: &[(u32, Option<usize>)], hash: u32) -> Vec<bool> {
    let mut under = vec![false; nodes.len()];
    for (i, u) in under.iter_mut().enumerate() {
        let mut at = nodes[i].1;
        // At most as many steps as there are nodes, whatever the parents.
        for _ in 0..nodes.len() {
            let Some(&(name, parent)) = at.and_then(|p| nodes.get(p)) else {
                break;
            };
            if name == hash {
                *u = true;
                break;
            }
            at = parent;
        }
    }
    if under.contains(&true) {
        under
    } else {
        Vec::new()
    }
}

/// A gun model's case node ([`EJECT`]), model space.
pub fn eject_node(model: &m2_assets::model::Model) -> Option<Case> {
    let i = model.nodes.iter().position(|n| n.name_hash == EJECT)?;
    let (_, turn, at) = (model.node_to_model(i as u16)?).to_scale_rotation_translation();
    Some(Case { at, turn })
}

/// The grenade launcher (its template, `Grenade Launcher`): 75 rounds a
/// minute from a clip of 6; its round (`GL Projectile`) flies at 20 m/s
/// under the whole of gravity and bursts where it lands (`SpawnOnDeath`
/// an `Explosion (Grenade)`). A round that never lands bursts this far
/// out, metres.
pub const LAUNCHER_CLIP: u32 = 6;
/// Rounds the grenade launcher keeps beyond its clip: its reserve is
/// "very limited" (the wiki), and taken up it comes with 3 clips, the
/// footage's "6 2", which a heavy ammunition pickup tops up to.
pub const LAUNCHER_SPARE: u32 = 2 * LAUNCHER_CLIP;
const LOB_GAP: f32 = 60.0 / 75.0;
const LOB_SPEED: f32 = 20.0;
const LOB_FLASH: f32 = 0.45;

/// The carbine's clip (its template's `iClipSize`, the HUD's 30) and the
/// rounds it keeps beyond it: its template's `MaxAmmoReserve` is 9, which
/// counts clips (every fired weapon's is 0 to 9, whatever its clip), and
/// which the first contract's scripts fill it to. Her rifle's own are in
/// [`Rifle`].
pub const RIFLE_CLIP: u32 = 30;
pub const RIFLE_SPARE: u32 = 9 * RIFLE_CLIP;

/// Her rifle, as its template says: the first contract's scripts hand
/// every hero the `Carbine`; in free roam each has their own, the one
/// their template's `EquipmentLink`s give (Jennifer the `Bullpup Rifle`,
/// Mattias the `Assault Rifle`, Chris the `Carbine`).
#[derive(Clone, Debug, PartialEq)]
pub struct Rifle {
    /// Its template's name.
    pub name: String,
    /// Which model of the [`Arsenal`] it is: "m4", "ak47" or "bullpup".
    pub model: &'static str,
    /// Seconds between shots (`RateOfFire`: the carbine's 562 a minute).
    pub gap: f32,
    /// Rounds a clip, and rounds kept beyond it (`MaxAmmoReserve` clips).
    pub clip: u32,
    pub spare: u32,
    /// Its round's `Damage` (the carbine's 6), all `Bullet`s.
    pub damage: f32,
    /// Its template, and its model's name hash, if read from the data.
    pub template: Option<u32>,
    pub model_hash: Option<u32>,
    /// One shot a pull (`FireType` 1), and rounds a shot (the shotgun's
    /// 10).
    pub semi: bool,
    pub pellets: u32,
    /// Its round as its template gives it: range falloff, damage key,
    /// speed, blast.
    pub ammo: Option<Ammo>,
    /// How its rounds fly, and how long it takes to lock on (homing
    /// launchers) and from how far.
    pub flight: Flight,
    pub lock_on: Option<(f32, f32)>,
    /// Its `Equipment` carry class (name hash: `Rifle`, `Pistol`,
    /// `Rocket`), which picks the clips she holds it with; `None` read as
    /// a rifle's in the rifle's place and a rocket's in the launcher's.
    pub class: Option<u32>,
    /// Its own name in the clip tables
    /// ([`m2_engine::weapons::WeaponSpec::clip_name`]).
    pub clip_name: Option<u32>,
    /// Its shots' sound set, muzzle flash and scatter, as its template
    /// gives them.
    pub feel: Feel,
    /// What the HUD shows of it (`WeaponUI`), if its template says.
    pub ui: Option<m2_engine::weapons::GunUi>,
    /// How it sets her camera (`HumanCameraModifier`), if its template
    /// says.
    pub camera: Option<m2_engine::weapons::CameraFeel>,
    /// Its scope's zoom (`WeaponScope`).
    pub scope: Option<m2_engine::binocular_camera::ZoomParams>,
    /// How soldiers rate it, carried (`WeaponHint`), if its template says.
    pub hint: Option<m2_engine::weapons::FireHint>,
}

impl Default for Rifle {
    fn default() -> Self {
        Self {
            name: "Carbine".to_owned(),
            model: "m4",
            gap: 60.0 / 562.0,
            clip: RIFLE_CLIP,
            spare: RIFLE_SPARE,
            damage: 6.0,
            template: None,
            model_hash: Some(m2_assets::name_hash("global_weapon_m4")),
            semi: false,
            pellets: 1,
            ammo: None,
            flight: Flight::Round,
            lock_on: None,
            class: None,
            clip_name: None,
            feel: Feel::default(),
            ui: None,
            camera: None,
            scope: None,
            hint: None,
        }
    }
}

impl Rifle {
    /// Gun template `name`'s, as the template database reads.
    pub fn of(name: &str, gun: &m2_engine::tuning::HandGun) -> Self {
        let model = match gun.model {
            Some(m) if m == m2_assets::name_hash("global_weapon_bullpup") => "bullpup",
            Some(m) if m == m2_assets::name_hash("global_weapon_ak47") => "ak47",
            _ => "m4",
        };
        let clip = gun.clip.max(1);
        Self {
            name: name.to_owned(),
            model,
            gap: 60.0 / gun.rate_of_fire,
            clip,
            spare: gun.reserve_clips * clip,
            damage: gun.damage,
            template: Some(gun.template),
            model_hash: gun.model,
            ..Self::default()
        }
    }

    /// Any gun, as its template says ([`WeaponSpec`]).
    pub fn from_spec(spec: &WeaponSpec) -> Self {
        let model = match spec.model {
            Some(m) if m == m2_assets::name_hash("global_weapon_bullpup") => "bullpup",
            Some(m) if m == m2_assets::name_hash("global_weapon_ak47") => "ak47",
            Some(m) if m == m2_assets::name_hash("global_weapon_rpg") => "rpg",
            Some(m) if m == m2_assets::name_hash("global_weapon_mgl") => "mgl",
            _ => "m4",
        };
        Self {
            name: spec.name.clone(),
            model,
            gap: spec.gap(),
            clip: spec.clip,
            spare: spec.reserve_clips * spec.clip,
            damage: spec.ammo.damage,
            template: Some(spec.template),
            model_hash: spec.model,
            semi: spec.semi,
            pellets: spec.pellets,
            ammo: Some(spec.ammo),
            flight: spec.flight(),
            lock_on: spec.lock_on,
            class: spec.class,
            clip_name: spec.clip_name,
            feel: spec.feel,
            ui: spec.ui,
            camera: spec.camera,
            scope: spec.scope,
            hint: spec.hint,
        }
    }

    /// The launcher the alpha knew before it read any (no template
    /// database: tests, a model viewer): the RPG's 60 a minute, a rocket
    /// a clip and 3 spare (its template's), or the crate's grenade
    /// launcher's 75, 6 and 2 clips.
    pub fn launcher(weapon: Weapon) -> Self {
        match weapon {
            Weapon::GrenadeLauncher => Self {
                name: "Grenade Launcher".to_owned(),
                model: "mgl",
                gap: LOB_GAP,
                clip: LAUNCHER_CLIP,
                spare: LAUNCHER_SPARE,
                damage: 25.0,
                model_hash: Some(m2_assets::name_hash("global_weapon_mgl")),
                semi: true,
                flight: Flight::Lobbed,
                ..Self::default()
            },
            _ => Self {
                name: "RPG".to_owned(),
                model: "rpg",
                gap: RPG_RELOAD,
                clip: 1,
                spare: RPG_SPARE,
                damage: 100.0,
                model_hash: Some(m2_assets::name_hash("global_weapon_rpg")),
                semi: true,
                flight: Flight::Straight,
                ..Self::default()
            },
        }
    }

    /// Which slot tag it goes under: a bullet gun is her rifle; a launcher
    /// the RPG's place, lobbing ones as the grenade launcher.
    pub fn slot(&self) -> Weapon {
        match self.flight {
            Flight::Round => Weapon::Rifle,
            Flight::Lobbed => Weapon::GrenadeLauncher,
            Flight::Straight | Flight::Homing => Weapon::Rpg,
        }
    }

    /// Its rounds' speed from her hands, m/s: its template's (`Velocity`
    /// times `HumanBoost`), else `fallback`.
    pub fn speed(&self, fallback: f32) -> f32 {
        self.ammo
            .map(|a| a.human_speed())
            .filter(|&v| v > 0.0)
            .unwrap_or(fallback)
    }

    /// What its round does where it bursts.
    pub fn blast(&self) -> Option<Blast> {
        self.ammo.and_then(|a| a.burst())
    }
}
/// [`Combat::seat`] of a rider who fires none of the vehicle's weapons (a
/// passenger, or a gunner whose seat has none).
pub const NO_GUN: usize = usize::MAX;

/// Whether an AI gunner holds his trigger this frame, as soldiers fire:
/// his fire control's cycle ([`m2_engine::weapons::FireCycle`],
/// 0x822F0098) for a target `dist` metres off (3D), the pause doubled
/// while he is out of her view (`seen` false); without a hint, 2 s and
/// 2 s. His gun fires at its own rate while it is held.
fn gunner_pulls(
    cycle: &mut m2_engine::weapons::FireCycle,
    hint: Option<&m2_engine::weapons::FireHint>,
    dist: f32,
    seen: bool,
) -> bool {
    !matches!(
        cycle.trigger(hint, dist, seen, false),
        m2_engine::weapons::Trigger::Off
    )
}

/// An AI pilot's gun's timers: its fire cycle and burst (its mind's
/// +0x84 and +0x88, 0x822B0578), and the wait till the weapon can fire
/// again.
#[derive(Clone, Debug, Default)]
struct PilotGun {
    cycle: m2_engine::weapons::FireCycle,
    wait: f32,
    /// Its weapons' clips, by `Priority`.
    clips: Vec<m2_engine::weapons::AiClip>,
    /// How far its aim has wandered ([`Combat::wander_step`]).
    wander: AimWander,
}

/// The cosine of 0x822EC720's view half-angle as 0x822F0098 asks it
/// (1.5705 rad, read from its 8192-step sine table: 0): a gunship
/// ahead of her camera's heading, seen from above, is in view.
const PILOT_VIEW_COS: f32 = 0.0;

/// The seats of vehicle `v` whose riders fire something, the driver's
/// first.
pub fn armed_seats(v: &ParkedVehicle) -> Vec<u32> {
    let driver = m2_assets::name_hash("seat_driver");
    let mut seats = vec![driver];
    for m in &v.spec.armed {
        if !seats.contains(&m.seat) {
            seats.push(m.seat);
        }
    }
    seats
}

/// Whether one of `v`'s own crew sits in `seat`. A vehicle's gun is worked
/// only by whoever sits at it. From the 360 code: the fire control
/// (0x822C95D8) runs from a rider's own mind, whose weapon slots are filled
/// from the seat he sits in and no other (0x822EE6D8); and a template's
/// riders are made only for the seats its `Rider` records name (0x82408C30).
fn manned(v: &ParkedVehicle, seat: u32) -> bool {
    v.crew
        .iter()
        .any(|(name, _)| crate::hijack::seat_hash(name) == seat)
}

/// How often an army's vehicle's gun looks for a target, seconds (as a
/// soldier does, `npc::LOOK_EVERY`; inferred).
const CREW_LOOK: f32 = 0.2;
/// Seconds a vehicle gunner's fire control goes on at its last aim point
/// without seeing its target (0x822C95D8: 5 s for others than a person,
/// [`crate::npc::LOST_PERSON`] for a person).
const CREW_LOST: f32 = 5.0;

/// Whether a crew still holds its aim point after `unseen` seconds
/// without seeing its target ([`CREW_LOST`]).
fn crew_holds(unseen: f32) -> bool {
    unseen < CREW_LOST
}

/// A round's `HomingProjectile`: turn rate and widest angle (degrees),
/// proximity radius (metres).
type HomingRecord = (f32, f32, f32);

/// Vehicle `v`'s armed seat `seat`'s wire-guided weapon, if one: its
/// `HomingWeapon` record and its round's `HomingProjectile`.
fn tow_of(
    v: &crate::scene::ParkedVehicle,
    seat: usize,
) -> Option<(m2_engine::weapons::Seeker, Option<HomingRecord>)> {
    let &mount = armed_seats(v).get(seat)?;
    v.spec
        .armed
        .iter()
        .filter(|m| m.seat == mount)
        .find_map(|m| {
            m.weapon
                .seeker
                .filter(|s| s.kind == m2_engine::weapons::TOW)
                .map(|s| (s, m.weapon.ammo.homing))
        })
}

/// What a homing missile flies at: the vehicle it locked on, or (a TOW)
/// its mount's wire, by vehicle and armed seat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
    Vehicle(VehicleId),
    Wire((usize, usize)),
}

/// What a soldier's launcher does this frame ([`Combat::npc_seek`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seek {
    /// Not a homing launcher on her vehicle: as before.
    Unguided,
    /// Waiting for its lock.
    Held,
    /// Locked: fires, homing.
    Fire(Option<crate::homing::Homing<Guide>>),
}

/// An armed seat of an army's vehicle: see [`Combat::crews_fire`].
#[derive(Debug, Default)]
struct CrewGun {
    /// A homing gun's lock on her vehicle.
    seeking: crate::homing::Seeking<VehicleId>,
    slot: m2_engine::ai_target::Slot,
    /// Where the one in its slot is.
    at: Option<Vec3>,
    /// Its watch on that one's motion.
    watch: m2_engine::gunner_aim::Watch,
    look: f32,
    /// Seconds its target has gone unseen while it keeps the last aim
    /// point ([`CREW_LOST`]).
    unseen: f32,
    wait: f32,
    cycle: m2_engine::weapons::FireCycle,
    /// Whether its cycle had the trigger pulled when last asked.
    pulled: bool,
    clip: m2_engine::weapons::AiClip,
    /// How far its gunner's aim has wandered ([`Combat::wander_step`]).
    wander: AimWander,
}

/// Half the side of the world's box, metres: from the 360 code, the
/// world grid is set up (0x82278FB0 -> 0x82279480) with half-extents of
/// 4096 m (0x820D74FC) on every axis, rounded up to 256 m, about the
/// origin.
pub const WORLD_HALF: f32 = 4096.0;

/// Whether a projectile at `at` is still in the world. From the 360
/// code: a projectile's step (0x82295DF0, called by 0x822973D0 from the
/// projectile list's update 0x82298E50) moves it in steps of at most
/// 0.08 s and, once it is outside the world's box (0x82295BD0 ->
/// 0x82187B78, inclusive on both ends), sets its flag 0x40000000, which
/// has the list remove it (0x82298CD0) without a burst. Nothing else
/// expires it: no lifetime and no range; a hit (0x82296940) or the sea
/// ends it sooner.
pub fn in_world(at: Vec3) -> bool {
    at.abs().max_element() <= WORLD_HALF
}
/// What a carbine round does to crates and explosive props (theirs is
/// the alpha's own scale, not yet the damage table's).
const RIFLE_DAMAGE: f32 = 34.0;
/// The carbine round's `Damage`, which [`RIFLE_DAMAGE`] stands for.
const CARBINE_ROUND: f32 = 6.0;
/// Muzzle flashes: how long they last (a few frames) and how far they
/// reach from the muzzle, metres. Invented, to look like the game's.
const FLASH_TIME: f32 = 0.05;
/// A round's impact is set off this far short of where it strikes,
/// metres, so it shows off the face rather than half inside it
/// (invented).
const IMPACT_BACK: f32 = 0.05;
const RIFLE_FLASH: f32 = 0.3;
const RPG_FLASH: f32 = 0.7;
const MG_FLASH: f32 = 0.45;
/// A tank's main gun: a plume and a fireball about as wide as its turret,
/// burning as long as its template's muzzle flash (0.3 s for the AMX-30's,
/// as in the Xbox 360 playthrough) or this long.
const CANNON_FLASH: f32 = 5.0;
const CANNON_FIREBALL: f32 = 1.6;
const CANNON_FLASH_TIME: f32 = 0.3;
/// Vehicle guns without a template read: a tank's cannon (seconds to
/// reload, shell speed m/s) and the machine gun on anything else with a
/// turret (seconds between rounds, damage). From the 360 code: the fields'
/// registered defaults, what a weapon or round that sets none has. The
/// weapon schema (0x823EED38) registers `RateOfFire` 120 a minute
/// (0x820B8024), the projectile's (0x823EFB30) `Velocity` 50 m/s
/// (0x820B7FB8), the bullet's (0x823EFEF0) `Damage` 10 (0x820BAEEC).
const DEFAULT_RATE_OF_FIRE: f32 = 120.0;
const CANNON_RELOAD: f32 = 60.0 / DEFAULT_RATE_OF_FIRE;
/// Her turret's gun fires at the crosshair when it points within this of
/// it, radians; else along its barrel (invented; the 360 code's AI
/// riders wait for no such thing, [`Combat::gunners_fire`]).
const LAID: f32 = 0.06;
const SHELL_SPEED: f32 = 50.0;
const MG_GAP: f32 = 60.0 / DEFAULT_RATE_OF_FIRE;
/// A tank's machine gun beside its cannon, which the aim button fires: the
/// AMX-30's linked machine gun fires 450 rounds a minute (its template).
const TANK_MG_GAP: f32 = 60.0 / 450.0;
const MG_DAMAGE: f32 = 10.0;
/// How far a round flies from `from` along `dir` before it leaves the
/// world, metres. From the 360 code: a round has no range or lifetime of
/// its own. Its flight (0x82298E50) ends when it strikes something
/// (0x82297230) or when its place leaves the world's box (0x82296660 sets
/// flag 0x40000000 at +0x9C through 0x82295BD0; the round's radius there,
/// +0x88, is 0 from its constructor 0x822962F8, so only the box counts),
/// and the spawn refuses a round made outside it (radius -1). The box is
/// [`in_world`]'s, [`WORLD_HALF`] on every axis.
fn round_reach(from: Vec3, dir: Vec3) -> f32 {
    if !in_world(from) {
        return 0.0;
    }
    let mut reach = f32::INFINITY;
    for (p, d) in [(from.x, dir.x), (from.y, dir.y), (from.z, dir.z)] {
        if d > 1e-6 {
            reach = reach.min((WORLD_HALF - p) / d);
        } else if d < -1e-6 {
            reach = reach.min((-WORLD_HALF - p) / d);
        }
    }
    if reach.is_finite() {
        reach.max(0.0)
    } else {
        0.0
    }
}

/// How far gunners riding with her shoot when their weapon gives no
/// `WeaponHint`, metres: the fire controller's range without a hint
/// record (0x822C95D8 at 0x822CA79C: 80.0, 0x820BAF98), its least range
/// then 0. From the 360 code. (A mind whose +0x14 top byte is 0 reaches
/// 1.1 times its range, 0x82DE8C20; taken as on foot, so not a rider.)
const GUNNER_RANGE: f32 = 80.0;
/// Gunfire puts soldiers this close on alert. From the 360 code: each shot
/// a gun fires posts its message (0x2C49ADC9, 0x82283A10), and every mind
/// hears it as loud as 30 / (d + 30), d its distance from the shot's line
/// (0x822FA410, 0x822EBDB8); under 0.2 it hears nothing, so up to 120 m,
/// whatever its `Hearing`. Here d is from where the shot was fired, which is
/// never nearer than its line (the line isn't ported).
const ALERT_RANGE: f32 = 120.0;
/// A shot's loudness to a mind (0x822FA410), for [`ALERT_RANGE`].
#[cfg(test)]
fn shot_loudness(d: f32) -> f32 {
    let l = 30.0 / (d + 30.0);
    if l <= 0.2 { 0.0 } else { l }
}
/// A soldier's hit on her when his gun isn't read (the AK47
/// stands in; the rest hit as their own gun's round does,
/// [`Combat::npc_round`]): the "Assault Rifle Bullet" template's Damage
/// (the VZ soldiers' rifle, 9, `DamageKey` `Bullet`) times the game's
/// damage table's `Hero` row for a `Bullet` (0.25; see
/// `m2_engine::tuning::DamageTable`), whoever the hero is (all three
/// templates' `ModifierKey` is `Hero`). Any falloff with range is not
/// decoded.
const NPC_DAMAGE: f32 = 9.0 * 0.25;
// Her rounds do their round's `HeroMultiplier` times their `Damage` to
// people ([`m2_engine::weapons::Ammo::hero`]: the carbine's 3). Round 15
// stood 1.8 in for it, the least that fits the PC playthrough's first
// fight (3:36-3:48: the carbine kills three VZ deathsquad mooks of 75
// `Health` with 7, 13 and 10 rounds; 6 a round needs 13 hits, so a kill in
// 7 rounds needs at least 1.79 times). At 3, five hits kill at up to 15 m,
// and the footage's rounds per kill hold the misses.
/// A soldier's gun's cone, degrees, when its template isn't read (the
/// Assault Rifle's `ScatterMin`-sized 1.5; invented).
const NPC_CONE: f32 = 1.5;
/// What blasts do to her, of their damage: the game's damage table's
/// `Hero` row (all three heroes' `ModifierKey`) for the blasts'
/// `DamageKey`s. Her grenades', rockets', tank shells' and C4's
/// explosions are `Explosion` (0.2); the satellite bomb's and its final
/// strike's `ExplosionLarge` (0.5), its frag's `BulletLarge` (0.4). The
/// defaults are the table's cells as read on the test PC (rounds
/// 158-160, heroes round 04); the game reads them from the table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroDamage {
    pub explosion: f32,
    pub explosion_large: f32,
    pub bullet_large: f32,
}

impl Default for HeroDamage {
    fn default() -> Self {
        Self {
            explosion: 0.2,
            explosion_large: 0.5,
            bullet_large: 0.4,
        }
    }
}

/// What a round meets of a person on their feet: their `HumanPhys`
/// proxy capsule, from their feet to `ProxyCapsuleHeight`,
/// `ProxyCapsuleRadius` round (their template's; the registered defaults
/// are 0.4 and 1.8).
///
/// From the 360 code: a round's ray (`Projectile` submit 0x822973D0, mask
/// 0x223F6FDA, 0x222F6FDA without the ragdoll layer under a world flag)
/// sees both the proxy's layer (21) and the ragdoll's (20), and its hit
/// test (`Projectile_HitTest` 0x82296940) takes a hit on a kind-1
/// (`HumanPhys`) object's body. While a person stands, only the proxy is
/// in the world: the ragdoll's start (0x82427828) suspends the person's
/// physics (its +0x20, 0x821819E8: each body out of the world) and puts
/// the ragdoll's in (+0x1C, 0x821818D8: each body in), and its stop
/// (0x824279F8) does the reverse. Not ported: the crouched capsule
/// (`ProxyCapsuleCrouchHeight`).
fn shot_body(n: &crate::npc::Npc) -> m2_engine::gunner_aim::PersonBody {
    let (radius, height) = (n.motion.capsule_radius, n.motion.capsule_height);
    m2_engine::gunner_aim::PersonBody::standing(n.character.position, radius, height)
}
/// What she loses put out of a vehicle sunk under her ([`Combat::sank_out`]).
pub const SANK_OUT: f32 = 100.0;
/// Her healing without the scripts, as the hero script (module
/// 51728909, from samples) heals her: [`REGEN_AFTER`] quiet seconds after
/// the last hit ([`REGEN_AFTER_SURVIVAL`] in survival mode) each tick adds
/// [`HEAL_SHARE`] of the health she is missing (twice that in a seat), at
/// least 1, and the next comes max([`HEAL_PACE`] / that amount,
/// [`HEAL_SOONEST`]) seconds later, the amount taken before its floor of 1.
/// The engine itself raises no player's health over time (0x822889F8 and
/// the `RuntimeHealth` readers; docs/fidelity death.md).
const REGEN_AFTER: f32 = 7.5;
const REGEN_AFTER_SURVIVAL: f32 = 4.0;
const HEAL_SHARE: f32 = 0.03;
const HEAL_PACE: f32 = 2.5;
const HEAL_SOONEST: f32 = 0.3;
/// Where the health clamp (`Player.SetHealthClamp`) stops her health:
/// 3 with one player, 1 with two. From the 360 code (the health change
/// 0x822889F8: 0x820C7A20 when fewer than two players have joined,
/// counted by 0x82467A38, else 1).
const CLAMP_FLOOR: f32 = 3.0;
const CLAMP_FLOOR_COOP: f32 = 1.0;
/// While her survival mode is on, a hit someone dealt her does this much
/// of its damage. From the 360 code (0x822889F8, 0x820BB468), applied
/// only when the clamp is not holding her.
const SURVIVAL_DAMAGE: f32 = 0.1;
/// The motion blur's velocity multiplier as the game keeps it (its post
/// object's +0x34, 0.25 from its constructor 0x821BA6B0; no script sets
/// it, `Graphics.MotionBlur.SetVelocityMultiplier` going unused).
pub const MOTION_BLUR: f32 = 0.25;

/// The survival mode's beat at `t` seconds into it (0x82439B18): a rise
/// to 0.5 over 0.3 s and back to 0 by 0.6 s, `1 - k / (s^2 + k)` with
/// `k` 0.09 and `s` the time from the nearer end; `None` past 0.6 s,
/// where the 360 starts the beat again.
fn survival_beat(t: f32) -> Option<f32> {
    const K: f32 = 0.09;
    if t < 0.3 {
        Some(1.0 - K / (t * t + K))
    } else if t < 0.6 {
        Some(1.0 - K / ((0.6 - t) * (0.6 - t) + K))
    } else {
        None
    }
}
/// RPG: rocket speed (m/s), reload (s) and how far it flies.
const ROCKET_SPEED: f32 = 60.0;
const RPG_RELOAD: f32 = 1.0;
/// The RPG's rockets beyond the one loaded (its template's
/// `MaxAmmoReserve`: 3 clips of 1).
pub const RPG_SPARE: u32 = 3;
const ROCKET_RANGE: f32 = 400.0;
/// Grenade: throw speed (m/s), fuse (s), and seconds before she can throw
/// (or fire) again after starting a throw.
const THROW: f32 = 12.0;
const FUSE: f32 = 2.5;
/// A thrown grenade's (or designator's) friction where it touches.
///
/// From the 360 code: a thrown grenade is a prop rigid body, built by
/// the body builder `0x8216A290` from its model's `PHY2` record. That
/// builder starts from the Havok body description's defaults
/// (`0x82621820`: +0x9C 0.5, +0xA0 0.4) and then sets +0x9C to the
/// record's friction (+0x3C) and +0xA0 to 0.0. By the description's
/// field order and its 0.4 default, +0xA0 is the restitution
/// (inferred): props do not bounce.
///
/// From samples: the record's friction is 0.3 on 16,070 of the 16,088
/// bodies in `vz.wad`; the grenade model's own record was not looked up.
const THROWN_FRICTION: f32 = 0.3;
const THROW_GAP: f32 = RPG_RELOAD * 0.5;
/// Grenades she can carry (the `Grenade` template's `MaxAmmoReserve`);
/// her hero template starts her with them, and the hero script fills
/// every weapon she holds to its most.
pub const MAX_GRENADES: u32 = 9;
/// Whether she carries the C4 and the mines where nothing names her
/// weapons ([`Combat::carry_thrown`]).
const CARRIED: [bool; 2] = [true, false];
/// A melee bash: how far ahead of her it reaches (from her chest, or her
/// knees for a low one at something on the ground), how wide (the cosine
/// of its half-angle), how much it hurts what of the world's it meets (a
/// supply crate's 100 health: one blow opens it), and seconds before she
/// can bash or fire again. People are reached, hurt and shoved as the 360
/// does instead ([`m2_engine::melee`]).
/// What a blow reaches is the 360's for everything: the bash's box
/// ([`m2_engine::melee::HIGH`] or `LOW`, 0x8222AFE8's query), people,
/// vehicles and the world alike; what it deals is the damage table's
/// `MeleeBash` cell of the row of what it strikes, as it is (0x8222B2E8,
/// [`MELEE_ROUND`]). Inferred: the box's query against the world taken as
/// a ray along its middle, out to its far edge ([`box_reach`]).
fn box_reach(b: &m2_engine::melee::BashBox) -> f32 {
    b.middle.z + b.size.z * 0.5
}
/// A vehicle whose up axis leans further than this from straight up
/// (its cosine) lies on its side or roof, for a blow to right (invented).
const OVERTURNED_UP: f32 = 0.5;

/// Whether a vehicle whose up axis is `up` lies on its side or roof.
pub(crate) fn overturned(up: Vec3) -> bool {
    up.y < OVERTURNED_UP
}

/// Whether her blow's box `b` from `feet`, facing `facing`, reaches a
/// vehicle with its middle at `middle`, about `half` metres from its middle
/// to its side: as the box reaches a person ([`m2_engine::melee::reaches`]),
/// the vehicle taken as upright round it, `2 x half` tall from below its
/// middle.
fn within_bash(
    b: &m2_engine::melee::BashBox,
    feet: Vec3,
    facing: f32,
    middle: Vec3,
    half: f32,
) -> bool {
    let base = middle - Vec3::Y * half;
    m2_engine::melee::reaches(b, feet, facing, base, half, 2.0 * half)
}
/// What a person takes of a blow without a damage table (invented: with
/// one, the blow is their row's `MeleeBash` cell itself).
const BASH_DAMAGE: f32 = 60.0;
/// A blow's own `Damage` against what it strikes of the world: the 360's
/// blow deals the struck object's `MeleeBash` cell itself (0x8222B2E8:
/// the damage is set from 0x823987D0's cell, not scaled), so one of it.
const MELEE_ROUND: f32 = 1.0;
/// A person's `_HumanPhysics` `Mass`, kg (the registered default), that a
/// bash's impulse moves ([`m2_engine::melee::shove`]).
const BODY_MASS: f32 = 100.0;

/// How tall someone stands for a bash's boxes: their capsule's height, or
/// half a metre lying down (invented: the height of a body on the ground).
fn body_height(n: &crate::npc::Npc) -> f32 {
    if n.down.is_some() {
        0.5
    } else {
        n.character.height
    }
}
/// A blow's damage against the supply crates, which are not worn through
/// the damage table here (the alpha's own: their 100 health, one blow).
const BASH_BREAK: f32 = 100.0;

/// Whether a press of the bash button bashes: each press sends one bash,
/// refused only while she is in a bash already (`can_bash` false, or its
/// blow still to land), so presses during one are dropped, not queued.
/// No other wait: the next bash can start the step the last one's action
/// ends. From the 360 code (`MeleeBash_Start` 0x8222A828 skips an
/// attacker whose action is the high or low bash; `Player_OnFootUse`
/// 0x824333E0 sends one per press). The port also keeps her from bashing
/// mid-throw or mid-jump ([`Player::can_bash`]).
fn takes_bash(pressed: bool, can_bash: bool, blow_pending: bool) -> bool {
    pressed && can_bash && !blow_pending
}
/// A collapsing building: its world box (least, most), its model's box
/// (model to world, least and most in the model) and its model's
/// collision shape (model space), when it has one.
#[derive(Clone, Debug)]
pub struct CollapseBox {
    pub world: (Vec3, Vec3),
    pub model: (Mat4, Vec3, Vec3),
    pub shape: Option<m2_engine::CollisionShape>,
}

/// The eight ways a collapse looks along from each body it found, level:
/// along z, then x, then the diagonals (0x823977C8's table: 0.707 at
/// 0x82DE8B6C, -0.707 at 0x820F8CE8).
pub const COLLAPSE_WAYS: [Vec3; 8] = [
    Vec3::new(0.0, 0.0, 1.0),
    Vec3::new(0.0, 0.0, -1.0),
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(-1.0, 0.0, 0.0),
    Vec3::new(0.707, 0.0, 0.707),
    Vec3::new(0.707, 0.0, -0.707),
    Vec3::new(-0.707, 0.0, 0.707),
    Vec3::new(-0.707, 0.0, -0.707),
];

/// Where a soldier's rocket leaves his launcher `l`.
///
/// From the 360 code: a shot starts at its weapon's fire node
/// (`Gun_ShotLoop` 0x82283A10 → 0x8227F698: the weapon record's +0x34,
/// placed on the weapon's skeleton by 0x8241E538), a frame that would
/// otherwise fall back to the holder's own transform. Here that node is
/// the launcher model's muzzle marker ([`MUZZLE`]), the model held as
/// his gun is ([`Arsenal::in_hand`]). Invented: with no model to hold,
/// from over his shoulder (his chest and 0.4 m), as before.
pub fn npc_launcher_muzzle(
    arsenal: &Arsenal,
    n: &crate::npc::Npc,
    l: &m2_engine::weapons::NpcLauncher,
) -> Vec3 {
    let shoulder = n.chest() + Vec3::Y * 0.4;
    let (nodes, _) = n.rig.posed();
    let held = Held {
        body: n.model_matrix(),
        nodes: &nodes,
        grip: (n.hand, n.attach),
        two_handed: n.rig.two_handed,
    };
    launcher_muzzle(arsenal, l.model, &held).unwrap_or(shoulder)
}

/// A person holding a weapon: drawn at `body`, posed `nodes`, their right
/// hand and its attach point, and whether both hands hold it.
pub struct Held<'a> {
    pub body: Mat4,
    pub nodes: &'a [Mat4],
    pub grip: (Option<usize>, Option<usize>),
    pub two_handed: bool,
}

/// The muzzle of launcher model `model` (else the RPG's) as `held` holds
/// it, if the arsenal has one and it can be placed in the hands.
fn launcher_muzzle(arsenal: &Arsenal, model: Option<u32>, held: &Held<'_>) -> Option<Vec3> {
    let w = model
        .and_then(|h| arsenal.by_model.get(&h))
        .or(arsenal.rpg.as_ref())?;
    arsenal
        .in_hand(w, held.body, held.nodes, held.grip, held.two_handed)
        .map(|m| m.transform_point3(w.muzzle))
}

/// The line an AI crew's TOW wire is asked along: where its mount's gun
/// is and the way it points, as it is laid now.
///
/// From the 360 code: a wire-guided weapon asks each frame along its
/// holder's aim (0x82294C98 calling 0x82295400). For a holder that is not
/// a player (the weapon's +0x1C → +0x1C is 0), 0x82295400 takes the frame
/// of the holder's aim node (its record in table 0x836561E0, +0x34, placed
/// by 0x8241E538 on the holder's skeleton): its position, and its axis as
/// the direction. Without the node it takes the holder object's world
/// transform (0x823F8370): its position and its forward axis
/// (0x82855FB8). A player's line is her aim's (her record +0x120, +0x12C).
///
/// Inferred: the holder's aim node is the mount's first gun node (its
/// hardpoint, turned and tilted with the seat's turret), whose barrel is
/// its axis; a mount with no node falls back to the vehicle's own place
/// and forward.
pub fn tow_wire_line(v: &ParkedVehicle, body: Mat4, seat: u32) -> (Vec3, Vec3) {
    let node = v
        .spec
        .armed
        .iter()
        .find(|m| m.seat == seat && m.priority == 0)
        .and_then(|m| m.nodes.first().copied().flatten());
    gun_line(v, body, node)
}

/// The line along gun node `node` of `v` placed at `body`, as it is laid
/// ([`tow_wire_line`]); without one, the vehicle's place and forward.
fn gun_line(v: &ParkedVehicle, body: Mat4, node: Option<usize>) -> (Vec3, Vec3) {
    let forward = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
    let fallback = (body.transform_point3(Vec3::ZERO), forward);
    let Some(node) = node else {
        return fallback;
    };
    let Some(place) = v.spec.node_place(node, v.turret, &v.aims) else {
        return fallback;
    };
    let from = body.transform_point3(place.w_axis.truncate());
    let local = v
        .spec
        .barrel_of(node, v.turret, &v.aims)
        .unwrap_or_else(|| place.z_axis.truncate());
    (from, body.transform_vector3(local).normalize_or(forward))
}

/// Whether a collapse `c` catches a person standing at `feet` whose
/// capsule is `(radius, height)` (0x823977C8): among the bodies whose
/// bounds meet its world box widened [`COLLAPSE_REACH`] across and above
/// (0x82153F58, a box query, so the capsule's box, not a point), those
/// from whose position a line [`COLLAPSE_REACH`] long along one of
/// [`COLLAPSE_WAYS`] meets the collapsing object (0x8216E330, which tests
/// the line in the object's own frame against its shape: here its
/// model's collision shape; a model without one, its model's box).
///
/// The line starts at the body's position, its vfunc +0x3C: for a person
/// (vtable 0x820C7E48, 0x82181BB0) the origin of their object's world
/// transform (0x82185FE0 → 0x823F8370). Inferred: a person's object
/// stands at their feet, as their standing capsule runs up from there
/// (0x821771B0).
pub fn collapse_catches_at(c: &CollapseBox, feet: Vec3, (radius, height): (f32, f32)) -> bool {
    let lo = c.world.0 - Vec3::new(COLLAPSE_REACH, 0.0, COLLAPSE_REACH);
    let hi = c.world.1 + Vec3::splat(COLLAPSE_REACH);
    let (blo, bhi) = (
        feet - Vec3::new(radius, 0.0, radius),
        feet + Vec3::new(radius, height, radius),
    );
    if !(bhi.cmpge(lo).all() && blo.cmple(hi).all()) {
        return false;
    }
    let p = feet;
    let (to_world, blo, bhi) = c.model;
    let to_model = to_world.inverse();
    let from = to_model.transform_point3(p);
    COLLAPSE_WAYS.iter().any(|&way| {
        let d = to_model.transform_vector3(way * COLLAPSE_REACH);
        match &c.shape {
            Some(shape) => shape.segment_meets(from, d),
            None => segment_meets_box(from, d, blo, bhi),
        }
    })
}

/// Whether the segment from `from` along `d` (its whole length) meets the
/// box `lo`..`hi` (slabs).
fn segment_meets_box(from: Vec3, d: Vec3, lo: Vec3, hi: Vec3) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for i in 0..3 {
        if d[i].abs() < 1e-8 {
            if from[i] < lo[i] || from[i] > hi[i] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[i] - from[i]) / d[i], (hi[i] - from[i]) / d[i]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// How far beyond a collapsing building's box across and above it
/// catches people, metres (0x820BAEEC, 0x823977C8).
pub const COLLAPSE_REACH: f32 = 10.0;
/// What a collapse does, before the damage table's `ExplosionLarge` cell
/// (0x820CC0D4, 0x823977C8).
pub const COLLAPSE_DAMAGE: f32 = 300.0;

/// The `MaxForce` a blast throws people with when no template's is read
/// (a frag, which pushes with its blast, and a blast whose template the
/// data lacks): that of most of the game's explosions
/// (`fx_Explosion_Large`, `Explosion (Small)`, ...: 300). Invented: with
/// the install's data every other blast throws by its own.
const UNTEMPLATED_FORCE: f32 = 300.0;
/// How hard a rifle round shoves the one it kills, m/s.
const SHOT_PUSH: f32 = 2.0;
pub(crate) const REACH: f32 = 9.0;

/// Her way out of a vehicle that died under her, and how it went, for
/// the log and `--wreck-rider-check`: seconds since, the vehicle's origin
/// and where she was put out, the launch her ragdoll took, her health
/// then, when her ragdoll went live, the highest her limp body's root rose
/// over where she was put out, how far out it came to lie, and when she
/// was up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeathExit {
    pub t: f32,
    pub vehicle: Vec3,
    pub out: Vec3,
    pub launch: Vec3,
    pub hp: f32,
    pub hp_up: f32,
    pub live_at: Option<f32>,
    pub peak: f32,
    pub peak_at: f32,
    pub lay: f32,
    pub up_at: Option<f32>,
}

/// The satellite-guided bomb's blasts, from the template database's
/// laser-guided bomb ("Explosion (Airstike Bomb)" 80008e3f, its frag
/// "Explosion (Airstrike Frag)" 8000a3df, and its final strike 8000af7d
/// 2 s on): reach (metres) and damage at the heart, falling off as the
/// 360 falls a blast off ([`m2_engine::durability::blast_damage`]) to
/// their `MinDamage` (not read for these: taken as 0). The frag is stopped by
/// what stands between: the radio's word is to get behind cover.
pub const BOMB: (f32, f32) = (20.0, 100.0);
pub const BOMB_FRAG: (f32, f32) = (50.0, 300.0);
const BOMB_FINAL: (f32, f32) = (2.0, 500.0);
/// What a round does to a vehicle it hits: its bullet template's
/// `Damage` (the carbine's "Carbine Bullet" 6, the soldiers' "Assault
/// Rifle Bullet" 9, both `DamageKey` `Bullet`; the tank's and jeeps'
/// machine guns' "Heavy MG Bullet" 15, `BulletLarge`) times what the
/// game's damage table gives the vehicle's `ModifierKey` for that kind
/// (a `Car` takes 0.025 of a `Bullet`, 0.1 of a `BulletLarge`; a `Tank`
/// nothing). A vehicle the table doesn't cover takes nothing.
const RIFLE_ON_VEHICLE: (f32, Round) = (9.0, Round::Bullet);
const MG_ON_VEHICLE: (f32, Round) = (15.0, Round::BulletLarge);

/// What a soldier's round does to a vehicle: their gun's bullet template's
/// own `Damage` and `DamageKey` (a `BulletLarge` is one, any other a
/// `Bullet`); without a gun read, [`RIFLE_ON_VEHICLE`].
fn npc_round_on_vehicle(gun: Option<m2_engine::tuning::HandGun>) -> (f32, Round) {
    let Some(g) = gun else {
        return RIFLE_ON_VEHICLE;
    };
    let round = if g.damage_key == Some(m2_assets::name_hash("BulletLarge")) {
        Round::BulletLarge
    } else {
        Round::Bullet
    };
    (g.damage, round)
}

/// What vehicle `v` takes of a blast of `DamageKey` `key`: the damage
/// table's cell for its `ModifierKey` row and that key. From the 360 code
/// (0x82291640: the blast's damage at its distance times the cell).
/// Inferred: a blast of no key, or a vehicle or cell the table lacks,
/// takes all of it.
fn blast_cell(table: Option<&DamageTable>, v: &ParkedVehicle, key: Option<u32>) -> f32 {
    match (table, v.spec.tuning.key, key) {
        (Some(t), Some(row), Some(k)) => t.scale(row, k).unwrap_or(1.0),
        _ => 1.0,
    }
}

/// How far a blast at `at` is from a vehicle placed at `body` whose
/// box is `lo..hi` (its own frame): from the blast to the nearest point
/// of the box, none from inside it.
///
/// From the 360 code: area damage (0x82291640) takes the blast's centre
/// into the body's frame (0x82856220) and measures it to the box of the
/// body's shape (0x82291578: per axis, how far it lies outside the box),
/// then falls off by that distance over the blast's radius. Inferred:
/// the shape's box is the model's bounds. Before, the port used the
/// distance to the box's middle less a quarter of its longest side
/// (invented): a grenade beside an ambulance's flank reached it as if
/// against its side, at almost all of its damage.
fn box_distance(body: Mat4, (lo, hi): (Vec3, Vec3), at: Vec3) -> f32 {
    let local = body.inverse().transform_point3(at);
    local.distance(local.clamp(lo, hi))
}

/// Pushes vehicle `v` (`id`, placed at `body`) by blast `push` as the
/// 360 pushes a moving rigid body ([`BlastPush::rigid_pushes`],
/// 0x8215CBC8): five impulses up its world box, each per kg times its
/// mass, its `ExplosionFudge` scaling them, their change topped up per
/// axis ([`Physics::push_vehicle_topped`], 0x8215BF38).
///
/// [`BlastPush::rigid_pushes`]: m2_engine::durability::BlastPush::rigid_pushes
fn blast_push_vehicle(
    physics: &mut Physics,
    v: &ParkedVehicle,
    id: m2_engine::VehicleId,
    body: Mat4,
    push: m2_engine::durability::BlastPush,
) {
    // Sized by its body's collision, as the 360 sizes the Havok body it
    // pushes; its drawn box without one.
    let (lo, hi) = physics
        .vehicle_body_box(id)
        .unwrap_or_else(|| world_box(body, v.spec.bounds));
    // One blast's impulses together, their change topped up per axis
    // against the speed before (0x8215BF38): each blast on its own, as
    // each explosion action pushes in its own step call.
    // Each impulse per kg times the body's own mass, as 0x8215CBC8 sizes it
    // (0x8262C120 of the body it pushes), so its speed change is the per-kg
    // push whatever the body weighs (q728 30d6b115: sized by the spec's
    // mass, half the Phoenix body's, every push came out halved).
    let mass = physics.vehicle_chassis_mass(id).unwrap_or(v.spec.mass);
    let pushes: Vec<(Vec3, Vec3)> = push
        .rigid_pushes(lo, hi, fudge(v))
        .into_iter()
        .map(|(per_kg, point)| (per_kg * mass, point))
        .collect();
    let before = physics.vehicle_velocity(id);
    physics.push_vehicle_topped(id, &pushes);
    // Log only: the push's linear change before and after the per-axis
    // top-up (0x8215BF38), up part apart.
    let raw: Vec3 = pushes.iter().map(|p| p.0).sum::<Vec3>() / mass.max(1.0);
    let topped = physics.vehicle_velocity(id) - before;
    eprintln!(
        "blast push: the {} (body {mass:.0} kg, spec {:.0} kg) from {before:.3}: raw {raw:.3} (up {:.3}), topped {topped:.3} (up {:.3})",
        v.spec.label, v.spec.mass, raw.y, topped.y
    );
}

/// The world box round a model box `(lo, hi)` placed at `at`.
fn world_box(at: Mat4, (lo, hi): (Vec3, Vec3)) -> (Vec3, Vec3) {
    let mut out = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for x in [lo.x, hi.x] {
        for y in [lo.y, hi.y] {
            for z in [lo.z, hi.z] {
                let p = at.transform_point3(Vec3::new(x, y, z));
                out = (out.0.min(p), out.1.max(p));
            }
        }
    }
    out
}

/// How hard a blast throws vehicle `v`, of its usual: its
/// `ExplosionFudge`. From the 360 code (0x8215CA38: the blast's impulse
/// is its strength times the fudge times its falloff), where the fudge
/// scales the push, not the damage.
fn fudge(v: &ParkedVehicle) -> f32 {
    v.spec.tuning.blast_scale.unwrap_or(1.0)
}

/// A round's `DamageKey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Round {
    Bullet,
    BulletLarge,
}
/// Below its `TickDamage` health a vehicle burns down this fast, health a
/// second (the template's 1 every 0.5 s, read as seconds).
const BURN_DOWN: f32 = 2.0;

/// How often the effects vehicles' parts keep going are kept up, seconds
/// (well inside a held effect's life).
const PART_FX_EVERY: f32 = 0.3;
/// What the bomb leaves burning: this many fires within this far
/// (metres), each for between these (seconds; the videos: 4 to 6 s).
const BOMB_FIRES: usize = 5;
const BOMB_FIRE_SPREAD: f32 = 9.0;
const BOMB_FIRE_TIME: (f32, f32) = (4.0, 6.0);

/// A hand weapon's model and where its muzzle is, model space.
#[derive(Debug)]
pub struct WeaponModel {
    pub model: GpuModel,
    pub muzzle: Vec3,
    /// Where its spent cases fly from: its model's `ShellEjectHardpoint`
    /// node ([`EJECT`]), if it has one.
    pub eject: Option<Case>,
    /// Weapon to right-hand transform held in both hands (aiming, or at
    /// the ready).
    pub grip: Mat4,
    /// The hand `grip` is relative to: the rear (trigger) hand of the aim
    /// pose.
    pub grip_hand: Option<usize>,
    /// The aim pose's front hand, and where the grip sits in the rear
    /// hand (its space): held in both hands, the barrel runs from the
    /// rear hand towards the front one in whatever pose she is in
    /// ([`Self::in_hand`]).
    pub grip_front: Option<(usize, Vec3)>,
    /// Carried low in the right hand alone, muzzle forward and down as
    /// the game's player carries a rifle: where the grip sits in the hand
    /// (hand space), and the weapon's turn in the body's space, so it
    /// points the same way however the hand turns.
    pub carry: Option<(Vec3, Quat)>,
    /// How it hangs when slung.
    pub hang: Hang,
    /// Per node, whether it is its loaded round ([`round_nodes`]): not
    /// drawn while its clip is empty.
    pub round: Vec<bool>,
}

impl WeaponModel {
    /// Queues it at `at`, its loaded round only if `loaded`.
    pub fn draw(&self, queue: &mut m2_render::DrawQueue, at: Mat4, loaded: bool) {
        if loaded || self.round.is_empty() {
            self.model.draw(queue, at);
        } else {
            self.model.draw_hiding(queue, at, &self.round);
        }
    }
}

/// The weapon models, once loaded.
#[derive(Debug, Default)]
pub struct Arsenal {
    pub rifle: Option<WeaponModel>,
    pub rpg: Option<WeaponModel>,
    pub rocket: Option<WeaponModel>,
    pub grenade: Option<WeaponModel>,
    /// The grenade launcher and its 40 mm round.
    pub launcher: Option<WeaponModel>,
    pub round: Option<WeaponModel>,
    /// Her own rifle, the carbine (soldiers carry the AK47), and the
    /// satellite designator.
    pub carbine: Option<WeaponModel>,
    pub designator: Option<WeaponModel>,
    /// Jennifer's own rifle (Mattias's is the AK47).
    pub bullpup: Option<WeaponModel>,
    /// Every other hand weapon's model the game's templates name, by its
    /// model name's hash.
    pub by_model: std::collections::HashMap<u32, WeaponModel>,
    /// The right hand's node in the human skeleton, and its attach point.
    pub hand: Option<usize>,
    pub attach: Option<usize>,
    /// The attach points on her back, right and left ([`BACK_ATTACH`]),
    /// and her lower spine and neck ([`SPINE`], [`NECK`]).
    pub back: [Option<usize>; 2],
    pub spine: Option<usize>,
    pub neck: Option<usize>,
}

impl Arsenal {
    /// The weapon models' bytes in memory, for the memory log
    /// ([`crate::mem_log`]).
    pub fn memory(&self, seen: &mut m2_engine::memory::Seen) -> m2_engine::memory::Held {
        let named = [
            &self.rifle,
            &self.rpg,
            &self.rocket,
            &self.grenade,
            &self.launcher,
            &self.round,
            &self.carbine,
            &self.designator,
            &self.bullpup,
        ];
        let mut held = m2_engine::memory::Held::new("hand weapons", 0, 0);
        for w in named.into_iter().flatten().chain(self.by_model.values()) {
            held.count += 1;
            held.bytes += w.model.memory(seen) + m2_engine::memory::vec(&w.round);
        }
        held
    }

    /// Adds weapon `name`, gripped in `rig`'s right hand, with its muzzle
    /// and case node.
    pub fn add(
        &mut self,
        name: &str,
        model: GpuModel,
        points: (Vec3, Option<Case>),
        rig: Option<&Rig>,
    ) {
        let w = Some(self.hold(name == "mgl", model, points, rig));
        match name {
            "ak47" => self.rifle = w,
            "rpg" => self.rpg = w,
            "rocket" => self.rocket = w,
            "grenade" => self.grenade = w,
            "mgl" => self.launcher = w,
            "40mm" => self.round = w,
            "m4" => self.carbine = w,
            "detonator" => self.designator = w,
            "bullpup" => self.bullpup = w,
            _ => {}
        }
    }

    /// Adds the hand weapon whose model name hashes to `hash`.
    pub fn add_model(
        &mut self,
        hash: u32,
        model: GpuModel,
        points: (Vec3, Option<Case>),
        rig: Option<&Rig>,
    ) {
        let launcher = hash == m2_assets::name_hash("global_weapon_mgl");
        let w = self.hold(launcher, model, points, rig);
        self.by_model.insert(hash, w);
    }

    /// The model of gun `gun`: its own model, else the one of the alpha's
    /// it stands in for.
    /// Sets the round's nodes ([`round_nodes`]) of the weapon added as
    /// `name` ([`Self::add`]) or of model `hash` ([`Self::add_model`]).
    pub fn set_round(&mut self, name: Option<&str>, hash: Option<u32>, round: Vec<bool>) {
        let w = match (name, hash) {
            (Some("rpg"), _) => self.rpg.as_mut(),
            (Some("mgl"), _) => self.launcher.as_mut(),
            (_, Some(h)) => self.by_model.get_mut(&h),
            _ => None,
        };
        if let Some(w) = w {
            w.round = round;
        }
    }

    pub fn of_gun(&self, gun: &Rifle) -> Option<&WeaponModel> {
        gun.model_hash
            .and_then(|h| self.by_model.get(&h))
            .or_else(|| match gun.model {
                "rpg" => self.rpg.as_ref(),
                "mgl" => self.launcher.as_ref(),
                _ => self.hers(gun),
            })
    }

    /// `model` held in `rig`'s right hand, hung as a launcher or not.
    fn hold(
        &mut self,
        launcher: bool,
        model: GpuModel,
        (muzzle, eject): (Vec3, Option<Case>),
        rig: Option<&Rig>,
    ) -> WeaponModel {
        let mut w = WeaponModel {
            model,
            muzzle,
            eject,
            grip: Mat4::IDENTITY,
            grip_hand: None,
            grip_front: None,
            carry: None,
            hang: if launcher { HANG_LAUNCHER } else { HANG_DOWN },
            round: Vec::new(),
        };
        if let Some(r) = rig {
            self.nodes_of(r);
            fit(&mut w, r);
        }
        w
    }

    /// Every weapon held in `rig`'s hands and hung on its back from now
    /// on, in place of the rig they were held by: a new hero's skeleton
    /// has its own nodes (Mattias's 116 are not Jennifer's 92), and the
    /// weapons mostly load during the front end, before the hero is
    /// picked, so they were held by the default hero's.
    pub fn rehold(&mut self, rig: &Rig) {
        self.nodes_of(rig);
        let named = [
            &mut self.rifle,
            &mut self.rpg,
            &mut self.rocket,
            &mut self.grenade,
            &mut self.launcher,
            &mut self.round,
            &mut self.carbine,
            &mut self.designator,
            &mut self.bullpup,
        ];
        for w in named
            .into_iter()
            .flatten()
            .chain(self.by_model.values_mut())
        {
            fit(w, rig);
        }
        eprintln!(
            "weapons: held by a {}-node skeleton: hand {:?}, attach {:?}, back {:?}, spine {:?}, neck {:?}",
            rig.skeleton.len(),
            self.hand,
            self.attach,
            self.back,
            self.spine,
            self.neck
        );
    }

    /// The hand, attach point, back, spine and neck nodes of `rig`'s
    /// skeleton.
    fn nodes_of(&mut self, rig: &Rig) {
        let s = &rig.skeleton;
        self.hand = rig.rifle_hand();
        self.attach = right_attach(s);
        self.back = BACK_ATTACH.map(|h| node(s, h));
        self.spine = node(s, SPINE);
        self.neck = node(s, NECK);
    }

    /// The model `what` flies as: a rocket or lobbed round its own where
    /// its template names one and it has loaded, else the RPG rocket or
    /// the 40 mm round. `None`: nothing to draw ([`Flying::Shot`]'s own
    /// model is drawn by its hash).
    pub fn flying(&self, what: Flying) -> Option<&WeaponModel> {
        let own = |m: Option<u32>| m.and_then(|m| self.by_model.get(&m));
        match what {
            Flying::Charge(m) => own(m),
            Flying::Rocket(m) => own(m).or(self.rocket.as_ref()),
            Flying::Grenade => self.grenade.as_ref(),
            Flying::Round(m) => own(m).or(self.round.as_ref()).or(self.grenade.as_ref()),
            Flying::Shot(_) => None,
        }
    }

    /// The model of her rifle `rifle`: else the carbine's, else the
    /// AK47's.
    pub fn hers(&self, rifle: &Rifle) -> Option<&WeaponModel> {
        match rifle.model {
            "bullpup" => self.bullpup.as_ref(),
            "ak47" => self.rifle.as_ref(),
            _ => None,
        }
        .or(self.carbine.as_ref())
        .or(self.rifle.as_ref())
    }

    /// The weapon model of hash `h`, if it is loaded.
    fn of_model(&self, h: u32) -> Option<&WeaponModel> {
        self.by_model.get(&h).or_else(|| {
            [
                &self.rifle,
                &self.carbine,
                &self.bullpup,
                &self.rpg,
                &self.launcher,
            ]
            .into_iter()
            .flatten()
            .find(|w| w.model.hash == h)
        })
    }

    /// The model of a person's gun: its template's own. None for no gun,
    /// or while its model isn't loaded: no other weapon stands in.
    pub fn npc_gun(&self, gun: Option<m2_engine::tuning::HandGun>) -> Option<&WeaponModel> {
        gun.and_then(|g| g.model).and_then(|h| self.of_model(h))
    }

    /// The weapon drawn in person `n`'s hands: the gun their template's
    /// `EquipmentLink`s hand them, else the launcher; none for someone
    /// handed neither. From the 360 code: a person's weapons are the list
    /// they carry (store 0x83656B58), attached when they are made
    /// (`RuntimeInventory_Create` 0x823F9FE8); an empty list attaches
    /// nothing. Swimming, it is away (as hers is). The port's own: only
    /// an army's people and those who fight show theirs, and one with
    /// both shows the gun even with the launcher up.
    pub fn in_persons_hand(&self, n: &crate::npc::Npc) -> Option<&WeaponModel> {
        if !(n.soldier || n.faction.is_some()) || !n.alive || n.swimming() {
            return None;
        }
        match n.gun {
            Some(_) => self.npc_gun(n.gun),
            None => self.of_model(n.launcher?.model?),
        }
    }

    /// Weapon to world for `weapon` slung on the back of a character
    /// drawn at `body` with posed node matrices `nodes`, from the attach
    /// point of `slot` (0 her right, 1 her left): down her back as her
    /// spine runs from its lower end up to her neck, whichever way she
    /// leans ([`slung_at`]).
    pub fn on_back(
        &self,
        weapon: &WeaponModel,
        body: Mat4,
        nodes: &[Mat4],
        slot: usize,
    ) -> Option<Mat4> {
        let (point, back) = self.back_at(body, nodes, slot)?;
        slung_at(
            weapon.muzzle,
            weapon.model.bounds,
            point,
            back,
            slot,
            weapon.hang,
        )
    }

    /// The attach point of `slot` on the back of a character drawn at
    /// `body` with posed node matrices `nodes`, and which way her back
    /// runs there, `(right, up)` (world space, not unit).
    fn back_at(&self, body: Mat4, nodes: &[Mat4], slot: usize) -> Option<(Vec3, (Vec3, Vec3))> {
        let at = |n: Option<usize>| Some(body.transform_point3(nodes.get(n?)?.w_axis.truncate()));
        let point = at(self.back.get(slot).copied().flatten())?;
        let [right_point, left_point] = self.back.map(at);
        let right = match (right_point, left_point) {
            (Some(r), Some(l)) if r.distance(l) > 0.02 => r - l,
            _ => body.transform_vector3(Vec3::NEG_X),
        };
        let up = match (at(self.spine), at(self.neck)) {
            (Some(s), Some(n)) if s.distance(n) > 0.05 => n - s,
            _ => body.transform_vector3(Vec3::Y),
        };
        Some((point, (right, up)))
    }

    /// Weapon to world for a character drawn at `body` with posed node
    /// matrices `nodes`, its right hand at node `hand` and the hand's
    /// attach point at `attach`: held in both hands (`two_handed`: a pose
    /// made for it, aiming or at the ready), else carried in the right.
    pub fn in_hand(
        &self,
        weapon: &WeaponModel,
        body: Mat4,
        nodes: &[Mat4],
        (hand, attach): (Option<usize>, Option<usize>),
        two_handed: bool,
    ) -> Option<Mat4> {
        if ATTACH_FRAME.load(Ordering::Relaxed)
            && let Some(a) = attach.and_then(|a| nodes.get(a))
        {
            return Some(body * *a);
        }
        let right = nodes.get(hand?)?;
        match weapon.carry {
            Some((at, turn)) if !two_handed => {
                Some(body * Mat4::from_rotation_translation(turn, right.transform_point3(at)))
            }
            _ => {
                let rear = weapon.grip_hand.and_then(|h| nodes.get(h)).unwrap_or(right);
                // The barrel from the rear hand towards the front one as
                // they are posed now: the aim's grip fitted the aim pose
                // alone, and running (its own clip, the rifle low across
                // her) it pointed down between her legs (playtest 5).
                let between = weapon.grip_front.and_then(|(front, at)| {
                    let dir = nodes.get(front)?.w_axis.truncate() - rear.w_axis.truncate();
                    let turn = turn(weapon.muzzle, dir)?;
                    Some(Mat4::from_rotation_translation(
                        turn,
                        rear.transform_point3(at),
                    ))
                });
                Some(body * between.unwrap_or(*rear * weapon.grip))
            }
        }
    }
}

/// The upper body of a human skeleton (from its hands), for clips laid
/// over the legs.
pub fn upper_body(skeleton: &Skeleton) -> Option<std::sync::Arc<[bool]>> {
    skeleton.upper_body(node(skeleton, RIGHT_HAND)?, node(skeleton, LEFT_HAND)?)
}

/// How a clip laid over the legs mixes with them: the 360's `UpperBody`
/// action over the `LowerBody` locomotion (the stance table's layered
/// rows, [`m2_engine::partition`]); for a skeleton without those bones,
/// a hard switch at [`upper_body`].
pub fn layers(skeleton: &Skeleton) -> Option<std::sync::Arc<m2_engine::partition::Layering>> {
    use m2_engine::partition::Layering;
    Layering::upper_over_lower(skeleton)
        .or_else(|| upper_body(skeleton).map(|m| Layering::from_mask(&m)))
        .map(std::sync::Arc::new)
}

/// The right- and left-hand nodes of a human skeleton.
pub fn hands(skeleton: &Skeleton) -> Option<(usize, usize)> {
    Some((node(skeleton, RIGHT_HAND)?, node(skeleton, LEFT_HAND)?))
}

/// How far below level a weapon carried in one hand points, radians.
const CARRY_DOWN: f32 = 0.95;
/// And how far out to the side, radians.
const CARRY_OUT: f32 = 0.17;

fn node(skeleton: &Skeleton, hash: u32) -> Option<usize> {
    skeleton.name_hashes.iter().position(|&h| h == hash)
}

/// Weapon to world for a weapon slung at `point` on a back running
/// `(right, up)` (world space, as posed), on her right (`slot` 0) or left:
/// along its length (the longest side of its `bounds`, the end its
/// `muzzle` is at down, or up as `hang` has it) down her back, leaning as
/// `hang` has it, flat against her back with its top to her side, its
/// middle [`SLUNG_DROP`] below the point and [`SLUNG_GAP`] behind it, or
/// lower to keep its top down (`hang`'s top).
fn slung_at(
    muzzle: Vec3,
    bounds: (Vec3, Vec3),
    point: Vec3,
    (right, up): (Vec3, Vec3),
    slot: usize,
    hang: Hang,
) -> Option<Mat4> {
    let right = right.try_normalize()?;
    let up = (up - right * up.dot(right)).try_normalize()?;
    let ahead = up.cross(right);
    // The weapon's own frame: along its length toward the muzzle's end,
    // its top, and the side they leave.
    let (lo, hi) = bounds;
    let (size, middle) = (hi - lo, (lo + hi) * 0.5);
    let long = (0..3).max_by(|&a, &b| size[a].total_cmp(&size[b]))?;
    let mut barrel = Vec3::ZERO;
    // Along it toward the end that hangs down.
    barrel[long] = if (muzzle[long] < middle[long]) != hang.muzzle_up {
        -1.0
    } else {
        1.0
    };
    let top = (Vec3::Y - barrel * barrel.y)
        .try_normalize()
        .unwrap_or(Vec3::Z);
    let own = m2_math::glam::Mat3::from_cols(barrel, top, barrel.cross(top));
    // Where they go on her back.
    let down = (-up - right * hang.lean).normalize();
    let side = if slot == 0 { right } else { -right };
    let to_side = (side - down * side.dot(down)).normalize();
    let turn = m2_math::glam::Mat3::from_cols(down, to_side, down.cross(to_side)) * own.transpose();
    // How far it reaches up and down her back from its middle.
    let reach = (0..3)
        .map(|k| (turn.col(k).dot(up) * size[k]).abs() * 0.5)
        .sum::<f32>();
    let lower = (reach - hang.drop - hang.top)
        .min(SLUNG_FLOOR - hang.drop - reach)
        .max(0.0);
    let origin = point - up * (hang.drop + lower) - ahead * SLUNG_GAP - turn * middle;
    Some(Mat4::from_cols(
        turn.x_axis.extend(0.0),
        turn.y_axis.extend(0.0),
        turn.z_axis.extend(0.0),
        origin.extend(1.0),
    ))
}

/// The right hand's weapon attach point.
pub fn right_attach(skeleton: &Skeleton) -> Option<usize> {
    node(skeleton, RIGHT_ATTACH)
}

/// Where in `nodes` (model space) a weapon's grip sits in `hand`: its
/// attach point in the palm, or for a skeleton without one, most of the
/// way from the wrist to the hand's first child.
fn palm(skeleton: &Skeleton, nodes: &[Mat4], hand: usize) -> Vec3 {
    let at = |n: usize| nodes[n].w_axis.truncate();
    let attach = [RIGHT_ATTACH, LEFT_ATTACH]
        .into_iter()
        .filter_map(|h| node(skeleton, h))
        .find(|&a| skeleton.parents.get(a) == Some(&Some(hand)));
    if let Some(a) = attach {
        return at(a);
    }
    match skeleton.parents.iter().position(|&p| p == Some(hand)) {
        Some(f) => at(hand).lerp(at(f), 0.6),
        None => at(hand),
    }
}

/// Weapon `w`'s hold in `rig`'s hands, two-handed and carried
/// ([`grip`], [`carry`]).
fn fit(w: &mut WeaponModel, rig: &Rig) {
    (w.grip, w.grip_hand, w.grip_front) = match grip(rig, w.muzzle) {
        Some((m, hand, front)) => (m, Some(hand), Some(front)),
        None => (Mat4::IDENTITY, None, None),
    };
    w.carry = carry(rig, w.muzzle);
}

/// Where a weapon with its muzzle at `muzzle` sits in the aim clip's
/// pose: grip in the rear hand, barrel towards the front one, upright
/// about the barrel; the rear hand's node; and the front hand's, with
/// where the grip sits in the rear hand (its space).
fn grip(rig: &Rig, muzzle: Vec3) -> Option<(Mat4, usize, (usize, Vec3))> {
    let skeleton = &rig.skeleton;
    let (rear, front) = rig.aim_hands()?;
    let aim = aim_clip(rig)?;
    let pose = aim.sample(skeleton, aim.info.duration * 0.5);
    let nodes = skeleton.model_matrices(&pose);
    let pr = nodes[rear].transform_point3(Vec3::ZERO);
    let pl = nodes[front].transform_point3(Vec3::ZERO);
    let at = palm(skeleton, &nodes, rear);
    Some((
        place(nodes[rear], at, muzzle, pl - pr)?,
        rear,
        (front, nodes[rear].inverse().transform_point3(at)),
    ))
}

/// The clip `rig` aims with: the hero's own ([`Rig::aim_clip`]), else
/// the aim clip by name, unless that is only another hero's.
fn aim_clip(rig: &Rig) -> Option<&m2_engine::BoundClip> {
    match rig.aim_clip {
        Some(i) => rig.clips.get(i),
        None => rig
            .clips
            .iter()
            .find(|c| c.hash == crate::npc::FightClips::AIM && !rig.foreign.contains(&c.hash)),
    }
}

/// Of a human skeleton's hands, (rear, front) in the aim clip: the
/// trigger hand and the one under the barrel. Without the clip, right
/// then left.
pub fn aim_hands(rig: &Rig) -> Option<(usize, usize)> {
    let skeleton = &rig.skeleton;
    let (rh, lh) = hands(skeleton)?;
    let Some(aim) = aim_clip(rig) else {
        return Some((rh, lh));
    };
    let forward = rig
        .locomotion
        .as_ref()
        .map_or(Vec3::Z, |l| Vec3::new(l.forward.x, 0.0, l.forward.y));
    let pose = aim.sample(skeleton, aim.info.duration * 0.5);
    let nodes = skeleton.model_matrices(&pose);
    let ahead = |n: usize| nodes[n].w_axis.truncate().dot(forward);
    Some(if ahead(rh) >= ahead(lh) {
        (lh, rh)
    } else {
        (rh, lh)
    })
}

/// How a weapon with its muzzle at `muzzle` is carried in the right hand
/// alone, from the idle clip's pose: the grip in the hand, and the barrel
/// forward (a little out to the hand's side) and [`CARRY_DOWN`] below
/// level, upright about the barrel, in the body's space.
fn carry(rig: &Rig, muzzle: Vec3) -> Option<(Vec3, Quat)> {
    let skeleton = &rig.skeleton;
    let idle = rig.gait_clip(m2_engine::Gait::Idle)?;
    let clip = &rig.clips[idle];
    let forward = rig.locomotion.as_ref()?.forward;
    let pose = clip.sample(skeleton, clip.info.duration * 0.5);
    let nodes = skeleton.model_matrices(&pose);
    let rh = rig.rifle_hand()?;
    let pr = nodes[rh].transform_point3(Vec3::ZERO);
    let at = nodes[rh]
        .inverse()
        .transform_point3(palm(skeleton, &nodes, rh));
    let ahead = Vec3::new(forward.x, 0.0, forward.y).normalize_or(Vec3::Z);
    // Turned a little out to the hand's side of the body, clear of the leg.
    let centre = skeleton
        .pelvis()
        .map_or(Vec3::ZERO, |p| nodes[p].w_axis.truncate());
    let side = (pr - centre).with_y(0.0);
    let out = (side - ahead * side.dot(ahead)).normalize_or_zero();
    let ahead = (ahead * CARRY_OUT.cos() + out * CARRY_OUT.sin()).normalize();
    let dir = ahead * CARRY_DOWN.cos() - Vec3::Y * CARRY_DOWN.sin();
    Some((at, turn(muzzle, dir)?))
}

/// The weapon-to-hand transform putting a weapon's grip at `at` (model
/// space) with its barrel (towards `muzzle`) along `dir`, upright about
/// the barrel, for a hand posed at `hand`.
fn place(hand: Mat4, at: Vec3, muzzle: Vec3, dir: Vec3) -> Option<Mat4> {
    Some(hand.inverse() * Mat4::from_rotation_translation(turn(muzzle, dir)?, at))
}

/// The turn putting a weapon's barrel (towards `muzzle`) along `dir`,
/// upright about the barrel.
fn turn(muzzle: Vec3, dir: Vec3) -> Option<Quat> {
    let dir = dir.normalize_or_zero();
    let barrel = muzzle.normalize_or_zero();
    if dir == Vec3::ZERO || barrel == Vec3::ZERO {
        return None;
    }
    let q = Quat::from_rotation_arc(barrel, dir);
    let flat = |v: Vec3| (v - dir * v.dot(dir)).normalize_or_zero();
    let (have, want) = (flat(q * Vec3::Y), flat(Vec3::Y));
    Some(Quat::from_axis_angle(dir, have.cross(want).dot(dir).atan2(have.dot(want))) * q)
}

/// Which weapon she has up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weapon {
    #[default]
    Rifle,
    Rpg,
    /// The first contract's supply crate's: taken up in the RPG's place.
    GrenadeLauncher,
}

impl Weapon {
    /// Rounds a clip holds: the HUD's 30 for the rifle, one rocket, and
    /// the grenade launcher's template's 6.
    pub fn clip(self) -> u32 {
        match self {
            Weapon::Rifle => Rifle::default().clip,
            Weapon::Rpg => 1,
            Weapon::GrenadeLauncher => LAUNCHER_CLIP,
        }
    }

    /// Its model's asset name (its template's `ModelName`).
    pub fn model_name(self) -> &'static str {
        match self {
            Weapon::Rifle => "global_weapon_ak47",
            Weapon::Rpg => "global_weapon_rpg",
            Weapon::GrenadeLauncher => "global_weapon_mgl",
        }
    }

    /// The weapons of hers whose models are known by name.
    pub const ALL: [Weapon; 3] = [Weapon::Rifle, Weapon::Rpg, Weapon::GrenadeLauncher];
}

/// The rounds of a weapon that runs out: in its clip, and stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rounds {
    pub clip: u32,
    pub stored: u32,
}

impl Rounds {
    /// `n` rounds: as many as a clip of `size` holds loaded, the rest
    /// stored.
    pub fn of(n: u32, size: u32) -> Self {
        let clip = n.min(size);
        Self {
            clip,
            stored: n - clip,
        }
    }

    pub fn total(self) -> u32 {
        self.clip + self.stored
    }
}

/// `r` reloaded into a clip of `size`: `None` when it is full or nothing
/// is stored to load.
fn topped_up(r: Rounds, size: u32) -> Option<Rounds> {
    (r.clip < size && r.stored > 0).then(|| Rounds::of(r.total(), size))
}

/// Something brief to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// A muzzle flash at the muzzle, `dir` the way the barrel points,
    /// `size` its length in metres.
    Flash { at: Vec3, dir: Vec3, size: f32 },
    /// Smoke, growing and rising.
    Smoke { at: Vec3, size: f32 },
    /// A fireball, growing.
    Fire { at: Vec3, size: f32 },
}

/// One of the game's own particle effects to set off: those a template
/// shows (its `RedEffectComponent`s), at `at`. A held one (`hold`) keeps
/// going, following `at`, while its source keeps asking for it (a fire,
/// a smoking wreck); the rest run once.
#[derive(Clone, Debug, PartialEq)]
pub struct GameFx {
    pub template: FxTemplate,
    pub at: Vec3,
    pub hold: Option<u64>,
    /// The frame it is set off in (the effect's +Z along `forward`, its
    /// +Y up): a launcher's flash and back-blast along the barrel, a
    /// rocket's smoke out of its tail. None: the world's frame.
    pub turn: Option<Quat>,
    /// What it is attached to, with its place and turn on it: its effects
    /// take the owner's whole transform each frame
    /// ([`m2_engine::particles::Particles::attach`]). None: placed by its
    /// calls alone.
    pub owner: Option<(u64, Vec3, Quat)>,
    /// Its object's surface and place, for a mesh effect started on it
    /// ([`m2_engine::particles::Surface`]): an effect whose template gives
    /// off over its object (`ParticlesPerSqMeter`) does so over this.
    pub surface: Option<(std::sync::Arc<m2_engine::particles::Surface>, (Vec3, Quat))>,
}

/// The owner key of prop `guid` (an effect a script started on its
/// hardpoint), for [`GameFx::owner`].
pub const fn prop_owner(guid: u32) -> u64 {
    (2 << 40) | guid as u64
}

/// The owner key of prop `guid` for an effect its model's state started
/// ([`Combat::state_shows`]): it goes with the prop as one on
/// [`prop_owner`] does, but stays where it was started (the port's own: in
/// the 360 it follows the prop too, 0x8222FA68).
pub const fn prop_state_owner(guid: u32) -> u64 {
    (3 << 40) | guid as u64
}

/// The owner key of vehicle `i` (index into the scene's vehicles), for
/// [`GameFx::owner`].
pub const fn vehicle_owner(i: usize) -> u64 {
    (1 << 40) | i as u64
}

/// The frame an effect set off along `forward` is turned to: its +Z along
/// `forward`, its +Y as near the world's up as that allows, as the
/// launcher's muzzle node and the rocket model lie (both with +Y up and
/// +Z out of the barrel or nose, from samples: the RPG's muzzle node
/// 0xB1486EF3 is unturned, 0.25 m along +Z).
pub fn fx_turn(forward: Vec3) -> Option<Quat> {
    let f = forward.try_normalize()?;
    let right = Vec3::Y.cross(f).try_normalize().unwrap_or(Vec3::X);
    let up = f.cross(right);
    Some(Quat::from_mat3(&m2_math::glam::Mat3::from_cols(
        right, up, f,
    )))
}

/// A template, by id, by name, or by its name's hash (a state machine's
/// `StartEmitter` names its effect so).
#[derive(Clone, Debug, PartialEq)]
pub enum FxTemplate {
    Id(u32),
    Name(String),
    Hash(u32),
}

/// Which blast template went off, as the fight knows it: by id (a
/// weapon's or a strike's blast) or by name (the satellite bomb's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blasted {
    Id(u32),
    Named(&'static str),
}

/// A sound the fight makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// A shooter let go of the trigger near `at` (her, or someone else:
    /// `npc`): a spinning gun's loop stops there, with its tail. From the
    /// 360 code: the loop starts as the trigger is pulled (0x82283070
    /// posts 0x3A0AB2EF) and stops as it is let go (0x822832F8 posts
    /// 0x603E7B14; both heard at 0x823617F8), not after a time.
    TriggerUp {
        at: Vec3,
        npc: bool,
    },
    /// A gun's shot: its template's sound set, if it has one (the cue it
    /// plays is the sound set's in the `Sounds` table,
    /// [`m2_engine::gun_sounds`]), and whether someone other than the
    /// hero fired it, and their number (0 for the hero), which picks
    /// their variant of the shot.
    Shot {
        at: Vec3,
        set: Option<u32>,
        npc: bool,
        shooter: u32,
    },
    /// A rocket or missile fired, a grenade lobbed, a tank's main gun: the
    /// weapon's sound set where its template has one (its cue is played
    /// as a shot's; every launcher's, cannon's and missile's reaches a
    /// sound but one, round 12 of the gap fills), else the alpha's own
    /// sound for each.
    Launch {
        at: Vec3,
        set: Option<u32>,
    },
    Lob {
        at: Vec3,
        set: Option<u32>,
    },
    /// A blast going off: its template where the fight knows it, whose
    /// `SoundEffect` says what it plays ([`m2_engine::spawn_sound`]); else
    /// the alpha's own blast.
    Explosion {
        at: Vec3,
        of: Option<Blasted>,
    },
    /// A blast that goes off with another (its frag): heard only as its
    /// own template's `SoundEffect` says, never with a sound standing in.
    Frag {
        at: Vec3,
        of: Blasted,
    },
    Cannon {
        at: Vec3,
        set: Option<u32>,
    },
    /// Her gun reloaded (heard as her own, flat): its template's sound set, whose
    /// reload cue the `Sounds` table gives ([`m2_engine::gun_sounds::GunCues::reload`]).
    Reload {
        set: Option<u32>,
    },
    /// A melee blow landing on something whose `SoundKey` is `key` (0:
    /// none), by someone whose weapon's sound set is `set` ([`Blow`]).
    Blow {
        at: Vec3,
        set: Option<u32>,
        key: u32,
    },
    /// A gun taken up off the ground (heard as her own, flat): its sound
    /// set, whose `equip_pickup` cue the `Sounds` table gives.
    Pickup {
        set: Option<u32>,
    },
    /// The satellite-guided bomb landing.
    Bomb {
        at: Vec3,
        of: Option<Blasted>,
    },
    /// A building the bomb brought down coming apart: the alpha's rumble,
    /// unless the messages its state sent just before at the same place
    /// ([`Sound::ObjectEvent`]) played a cue of its own.
    Collapse(Vec3),
    /// A pickup of `template` taken at `at` (walked over, or its
    /// ammunition taken with the use key): heard as its own `SoundEffect`
    /// set answers [`m2_engine::spawn_sound::TAKEN_EVENT`], nothing
    /// standing in.
    Taken {
        at: Vec3,
        template: u32,
    },
    /// A message an object's model state sent (`SendMessage`), heard as
    /// the 360's sound system hears it: the events
    /// [`m2_engine::spawn_sound::object_event`] gives it, played from the
    /// sound set of the object's template's `SoundEffect`.
    ObjectEvent {
        at: Vec3,
        template: u32,
        message: u32,
        param: u32,
    },
    /// An effect a model's state started (`StartEmitter`: a wreck's
    /// fire, a tank's hull blowing out) coming into being as an object of
    /// its template, `template`: heard only as that template's
    /// `SoundEffect` says ([`m2_engine::spawn_sound`]), nothing standing
    /// in.
    Created {
        at: Vec3,
        template: u32,
    },
    /// Something with no building's collapse (a fence, a sign) breaking:
    /// its template's `SoundKey` (`prop_sheetmetal_sml`).
    Break {
        at: Vec3,
        key: u32,
    },
    /// Two things meeting: the sound table's cue `key`
    /// ([`m2_engine::tuning::KeyTable::contact_cue`]) at `level` of its
    /// usual ([`m2_engine::tuning::contact_level`]), played through the
    /// contacts' one-shot pool, or the hits' when `hit` (a round striking),
    /// by `level` times `priority` (the two bodies' mass; a hit's damage
    /// cell) ([`m2_engine::sound_limits::OneShotPool`]).
    Contact {
        at: Vec3,
        key: u32,
        level: f32,
        priority: f32,
        hit: bool,
    },
}

/// What a vehicle met: another vehicle (its index) or a static.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Met {
    Vehicle(usize),
    Static(m2_engine::StaticKey),
}

/// A vehicle meeting something, new this tick: the collision event the
/// 360 posts for every new contact (0x82162BB8 to queue 0x8320C6F0),
/// which its sound pump hears (0x8235EFA0 -> 0x8235E3A8) whether or not
/// it is hard enough to damage anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The vehicle's index.
    pub vehicle: usize,
    pub met: Met,
    /// Where (world).
    pub at: Vec3,
    /// The contact normal, from the vehicle toward what it met.
    pub normal: Vec3,
    /// The closing speed along the normal (m/s).
    pub closing: f32,
    /// The two bodies' mass (kg, a fixed body 0): which three of a
    /// frame's are heard ([`m2_engine::tuning::CONTACTS_HEARD`]).
    pub mass: f32,
    /// The damage table's cell for the vehicle's key against what it met
    /// is over 0 (the sound table's first word, else its second).
    pub damaging: bool,
}

/// A vehicle meeting something that gives way rather than stands: a placed
/// object it knocks loose (gone from the statics by the time
/// [`Combat::world_crashes`] looks), or a prop that is a body of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseMet {
    /// The vehicle's index.
    pub vehicle: usize,
    pub key: m2_engine::StaticKey,
    pub at: Vec3,
    pub closing: f32,
    /// What it met's mass, kg.
    pub mass: f32,
}

/// What a round struck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Struck {
    /// A person (index into the people).
    Person(usize),
    /// A vehicle (its index).
    Vehicle(usize),
    /// Her, the hero.
    Her,
    /// The world: a static of the scene's if it was one, and the word of
    /// the triangle struck (0 none).
    Static(Option<StaticKey>, u32),
}

/// A round striking something, the hit event the 360 posts for it
/// (0x82296940 -> 0x8228D270, queue 0x83175048), which its sound pump
/// hears (0x8235EFA0 -> 0x8235E190).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub at: Vec3,
    /// The round's template (or its gun's; 0 none): its `SoundKey`.
    pub round: u32,
    /// Its `DamageKey` (0 none).
    pub kind: u32,
    pub struck: Struck,
    /// The damage table's cell for what it struck against the round, if
    /// known here (the world's is looked up where it is heard): over 0,
    /// the hit damages (the sound table's first word).
    pub cell: Option<f32>,
}

/// A melee blow landing on something, the sound event the 360 posts for
/// each thing a bash strikes (0x8222B2E8): the striker, the sound set of
/// the weapon in their hands (without one nothing is heard) and what was
/// struck, whose `SoundKey` picks the cue
/// ([`m2_engine::spawn_sound::BASH_EVENT`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blow {
    pub at: Vec3,
    pub set: Option<u32>,
    pub struck: Struck,
}

/// The [`m2_engine::tuning::CONTACTS_HEARD`] of `hits` that damage most,
/// most first: the 360 keeps three hit slots a frame (its sound
/// manager's +0x4C, 0x82361CE8), ranked by the damage cell
/// (0x8235E190 passes it as the priority).
pub fn heard_hits(mut hits: Vec<(Hit, f32)>) -> Vec<(Hit, f32)> {
    hits.sort_by(|a, b| b.1.total_cmp(&a.1));
    hits.truncate(m2_engine::tuning::CONTACTS_HEARD);
    hits
}

/// The `CONTACTS_HEARD` of `contacts` of the most mass, most first (the
/// 360's three slots a frame, 0x82361CE8).
pub fn heard_contacts(mut contacts: Vec<Contact>) -> Vec<Contact> {
    contacts.sort_by(|a, b| b.mass.total_cmp(&a.mass));
    contacts.truncate(m2_engine::tuning::CONTACTS_HEARD);
    contacts
}

/// A blow or a round that landed on something of the world's rather than
/// a person: where, how hard, and the static it hit if one of the
/// scene's (a supply crate's box), which takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    pub at: Vec3,
    pub damage: f32,
    pub key: Option<StaticKey>,
    /// The round's or blow's own `Damage`, and its `DamageKey` (name
    /// hash: `Bullet`, `BulletLarge`, `MeleeBash`; 0 for none): what the
    /// damage table's row of what it hit takes of it
    /// ([`crate::destruct::Destruction::wear`]).
    pub round: f32,
    pub kind: u32,
    /// Whether to her account: not a soldier's or a crew's.
    pub hers: bool,
}

/// A round with no blast striking something ([`Combat::round_strikes`]):
/// where it flew from, its way, how far it went, the person it hit if one,
/// what it does itself ([`OwnDamage`]) and its `DamageKey`, the vehicle that
/// fired it, and whether a soldier's.
#[derive(Clone, Copy, Debug)]
struct DirectHit {
    from: Vec3,
    dir: Vec3,
    d: f32,
    who: Option<usize>,
    damage: f32,
    key: Option<u32>,
    owner: Option<VehicleId>,
    army: bool,
}

/// A round's `DamageKey`: its ammunition's, a plain `Bullet` for none.
pub fn round_kind(key: Option<u32>) -> u32 {
    key.filter(|&k| k != 0)
        .unwrap_or_else(|| m2_assets::name_hash("Bullet"))
}

/// Rounds she has picked up for her rifle and RPG: the play keeps no
/// ammunition of their own, so these only add to what the HUD counts (the
/// grenade launcher's are kept, in [`Combat::launcher_rounds`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub rifle: u32,
    pub rockets: u32,
}

impl Picked {
    pub fn add(&mut self, weapon: Weapon, rounds: u32) {
        match weapon {
            Weapon::Rifle => self.rifle += rounds,
            Weapon::Rpg => self.rockets += rounds,
            Weapon::GrenadeLauncher => {}
        }
    }
}

/// What an ammunition pickup's `Pickup` records give her, by the weapons
/// she carries now ([`Combat::refill`]): rounds for her rifle and for the
/// gun in the launcher's place, grenades, C4 and mines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refill {
    pub rifle: u32,
    pub launcher: u32,
    pub grenades: u32,
    pub charges: u32,
    pub mines: u32,
}

impl Refill {
    /// Whether a weapon of hers takes any of it, with room for it or not.
    pub fn any(self) -> bool {
        self != Self::default()
    }

    /// How many of explosive `i` (0 grenades, 1 C4, 2 mines).
    fn explosives_mut(&mut self, i: usize) -> &mut u32 {
        match i {
            1 => &mut self.charges,
            2 => &mut self.mines,
            _ => &mut self.grenades,
        }
    }

    fn explosives(mut self, i: usize) -> u32 {
        *self.explosives_mut(i)
    }
}

/// An explosive in her hand, to draw: what it is, and whether on her
/// left hand's attach point (0xFA761573) rather than the right's
/// (0xF450ED0D).
///
/// From the 360 code (`Thrown_SpawnInHand` 0x8227F1C8, called by the
/// weapon handler 0x82280930 on a clip's `createexplosiveprop` event):
/// with nothing in her hand yet and a thrown weapon chosen, the weapon's
/// template is spawned at her, attached to the attach point by an identity
/// offset (store 0x83656008, key 0xFA761573 when the weapon record's
/// +0x30 has bit 0x40, `bCook`, else 0xF450ED0D) and kept as her item in
/// hand (weapon user +0x1C). The throw (`Weapon_Fire` 0x82284678) hands
/// that same object on as the thing thrown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldItem {
    pub what: Flying,
    pub left: bool,
}

/// A throw's steps from the grab to the release, for the check line the
/// release logs (#1558): the item must be in her hand from at most
/// [`ThrowWatch::LATE`] steps into the grab (its `createexplosiveprop` is
/// 0.01 s in) to the release, never leave it before, and the hand it is
/// in must be the raised one as it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThrowWatch {
    /// Steps seen.
    pub steps: u32,
    /// Steps before the item first appeared.
    pub before: u32,
    /// Steps without it after it had appeared.
    pub gaps: u32,
    seen: bool,
}

impl ThrowWatch {
    /// Steps the item may take to appear (a tenth of a second at 60 Hz).
    pub const LATE: u32 = 6;

    pub fn step(&mut self, held: bool) {
        self.steps += 1;
        match (held, self.seen) {
            (true, _) => self.seen = true,
            (false, false) => self.before += 1,
            (false, true) => self.gaps += 1,
        }
    }

    /// The check line: `held` what is in her hand as she lets go, and
    /// `raised` whether her left hand is the higher (`None`: no body).
    pub fn line(&self, held: Option<HeldItem>, raised: Option<bool>) -> String {
        let hand_ok = match (held, raised) {
            (Some(h), Some(left_up)) => h.left == left_up,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let pass = held.is_some() && self.gaps == 0 && self.before <= Self::LATE && hand_ok;
        format!(
            "throw-check: {} (in hand {} of {} steps, {} before it appeared, {} gaps; \
             it goes from the {} hand)",
            if pass { "PASS" } else { "FAIL" },
            self.steps - self.before - self.gaps,
            self.steps,
            self.before,
            self.gaps,
            match raised {
                Some(true) => "raised left",
                Some(false) => "raised right",
                None => "unknown",
            }
        )
    }
}

/// The left hand's weapon attach point.
pub fn left_attach(skeleton: &Skeleton) -> Option<usize> {
    node(skeleton, LEFT_ATTACH)
}

/// What flies, to draw: a rocket, a thrown grenade or a launched round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flying {
    /// A rocket: its own model's name hash, where its round names one.
    Rocket(Option<u32>),
    Grenade,
    /// A lobbed round, and its own model as a rocket's.
    Round(Option<u32>),
    /// C4 or a mine: its model's name hash.
    Charge(Option<u32>),
    /// A gun's round: its own model's name hash ([`Tracer`]).
    Shot(u32),
}

/// A round drawn on its way from a gun whose hit the alpha settles as it
/// fires (a vehicle's or an emplaced gun's): its template's model, flying
/// `dir` from `at` at the round's own speed until it has gone `left`
/// metres. Hers and the soldiers' fly as rounds of their own
/// ([`Projectile::Bullet`], [`Projectile::Army`]).
///
/// From samples: every round's template names a model (`ModelName`), a
/// glowing streak along +Z in its faction's colour, 2.1 m long and 7 cm
/// across on the rifles' and machine guns' rounds and 9.3 m on the
/// miniguns' and chain cannons'; the shotguns', sniper rifles' and
/// anti-material rifle's name none. From the 360 code: a round is an
/// object that flies (0x82298208, 0x82297230), at `Velocity` times
/// `HumanBoost` from any gun of the player's (the gun's +0x1C, looked up
/// in the player pool 0x83657FA8), so what is seen of a shot is that model
/// on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tracer {
    at: Vec3,
    dir: Vec3,
    speed: f32,
    left: f32,
    model: u32,
}

/// Something that happened to her worth a word from her.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remark {
    /// She killed someone, or wrecked an enemy's vehicle: the words true
    /// of them, as her victim ([`crate::npc::People::victim_words`]), when
    /// known. The 360 posts one event, `Destroy`, for both (0x822882C0).
    Kill(Vec<u32>),
    /// She wrecked a vehicle that is no known enemy's: nothing is said of
    /// it ([`Combat::remark_wreck`]).
    Wreck,
    /// She was hit.
    Hurt,
    /// She went down.
    Down,
    /// She got into a vehicle.
    Vehicle,
    /// Her health fell to a lower stage
    /// ([`m2_engine::chatter_lines::HealthStage`]): that stage's event.
    Worn(u32),
    /// A fire near her in her view first hurt something
    /// ([`m2_engine::chatter_lines::FIRE`]).
    Fire,
}

/// What her rifle's round in flight does where it strikes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shot {
    ammo: Option<m2_engine::weapons::Ammo>,
    /// Its damage when the gun's round template isn't read.
    damage: f32,
    /// The round's template, for the hit's sounds and marks.
    firing: u32,
    round: Round,
}

/// How fast her rifle's round flies, m/s: its `Velocity` times
/// `HumanBoost`, with no `MaxVelocity` cap (the 360's launch, 0x82298208).
/// Invented: 3000 m/s where the round's template isn't read.
fn bullet_speed(ammo: Option<m2_engine::weapons::Ammo>) -> f32 {
    ammo.map(|a| a.velocity * a.human_boost.max(1.0))
        .filter(|v| *v > 1.0)
        .unwrap_or(3000.0)
}

/// What a soldier's round in flight does where it lands: who fired it,
/// from where and with what, and whether it was fired at her.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ArmyRound {
    /// Where it left his muzzle: what she is hurt from.
    from: Vec3,
    /// His spawn, which it passes through, and his shooter id, by which
    /// those it hits are hurt.
    spawn: Option<u32>,
    shooter: u32,
    gun: Option<m2_engine::tuning::HandGun>,
    at_her: bool,
}

/// How fast a soldier's round flies, m/s: his gun's round's `Velocity`
/// alone, as `HumanBoost` is the player's only (the 360's launch,
/// 0x82298208, [`m2_engine::weapons::launch_speed`]). Invented: 3000 m/s
/// where his gun's round isn't read, as hers.
fn army_speed(gun: Option<m2_engine::tuning::HandGun>) -> f32 {
    gun.map(|g| g.speed).filter(|v| *v > 1.0).unwrap_or(3000.0)
}

/// Where a soldier's round flying `dir` from `at`, `len` this step, passes
/// her (her chest `her`): the nearest point of the step to her, if it
/// passes within 0.45 m and nothing it struck (`hit`, metres along) stops
/// it more than a metre before. The test is the one his hitscan round
/// made against the line to her (inferred), now made where she is as the
/// round goes by.
fn passes_her(at: Vec3, dir: Vec3, len: f32, hit: Option<f32>, her: Vec3) -> Option<(f32, Vec3)> {
    let s = (her - at).dot(dir).clamp(0.0, len);
    let closest = at + dir * s;
    (closest.distance(her) < 0.45 && hit.is_none_or(|d| d >= s - 1.0)).then_some((s, closest))
}

/// How a round from a vehicle's mount looks in flight, as its own template
/// has it. From samples: a projectile's template names its model
/// (`ModelName`) and carries its trail itself, as `RPG Rocket`
/// ([`fx::ROCKET`]) does.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// Its ammunition's template, whose effects trail it.
    template: u32,
    model: Option<u32>,
    /// Its number among the rounds so launched: its trail stays its own
    /// when another of the salvo bursts.
    id: u32,
}

/// The held effect's key for the trail of the round numbered `id`
/// ([`Look::id`]), apart from the hand launchers' rockets'.
fn trail_key(id: u32) -> u64 {
    (2 << 32) | (1 << 31) | u64::from(id & 0x7fff_ffff)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Projectile {
    /// A rocket, or a tank's shell (no smoke trail, its own model),
    /// passing through the vehicle that fired it; a homing one turns after
    /// the vehicle it was locked on, at its turn rate (radians a second).
    Rocket {
        at: Vec3,
        velocity: Vec3,
        flown: f32,
        shell: bool,
        /// A shell's own model's name hash (its round's `ModelName`).
        model: Option<u32>,
        owner: Option<VehicleId>,
        /// The person who fired it (their spawn), whom it passes through
        /// as the 360's projectile skips its owner.
        fired_by: Option<u32>,
        blast: Option<Blast>,
        homing: Option<crate::homing::Homing<Guide>>,
        /// Its round's `DamageKey` (`Rocket`): what a weak point it
        /// strikes takes of its blast ([`DamageTable::weak_point`]).
        key: Option<u32>,
        /// A soldier's: what it does isn't to her account.
        army: bool,
        /// A homing missile fired on a lock on her vehicle: its number
        /// for the scripts ([`crate::homing::ScriptSide`]).
        round: Option<u32>,
        /// What it does itself to what it strikes, blast or none
        /// ([`OwnDamage`]).
        direct: OwnDamage,
        /// Its round's `GravityScale`: how much of the world's gravity
        /// bends its path ([`m2_engine::ordnance::step`]).
        gravity: f32,
        /// Its round's `FlightNoise`, and the wobble it flies with once
        /// launched ([`m2_engine::ordnance::step_wobbling`]).
        noise: Option<m2_engine::ordnance::FlightNoise>,
        wobble: Option<m2_engine::ordnance::Wobble>,
        /// A vehicle's mount's: its own model and trail. `None`: the RPG
        /// rocket's stand in.
        look: Option<Look>,
    },
    Grenade {
        at: Vec3,
        velocity: Vec3,
        fuse: f32,
        blast: Option<Blast>,
        /// A soldier's, as a rocket's.
        army: bool,
        /// Its pull, m/s² ([`m2_engine::physics::thrown_gravity`]).
        fall: f32,
    },
    /// Her rifle's round: it flies at its speed, each step testing the
    /// line it flew, and strikes what it meets ([`Combat::bullet_hit`]).
    Bullet {
        at: Vec3,
        velocity: Vec3,
        flown: f32,
        shot: Shot,
    },
    /// A soldier's round from his hand gun: it flies at its speed, as
    /// hers does, and does where it lands what his hitscan round did
    /// ([`Combat::army_round_lands`]).
    Army {
        at: Vec3,
        velocity: Vec3,
        flown: f32,
        round: ArmyRound,
    },
    /// A grenade launcher's round: bursts where it lands.
    Round {
        at: Vec3,
        velocity: Vec3,
        flown: f32,
        blast: Option<Blast>,
        /// Its round's `GravityScale`, flown by the 360's ordnance step
        /// ([`m2_engine::ordnance::step`]); `None` for a bomb let go from a
        /// bay, which falls freely (inferred: the bay's `Bomb` template has
        /// a scale of 0 and no speed, so the step would hold it still).
        gravity: Option<f32>,
        /// As a rocket's; `None`: the 40 mm round's model, no trail.
        look: Option<Look>,
    },
    /// A thrown charge or mine: it sticks where it lands (C4) or lies
    /// there; C4 waits for the detonator (or its timer), a mine arms after
    /// `arm` seconds and goes off when someone or something comes within
    /// `reach`, or is gone after `life`.
    Charge {
        /// Its number among her throws, and its ammunition's template
        /// (`C4 Projectile`): what the scripts know it by
        /// ([`Combat::charges_lying`]).
        id: u32,
        ammo: u32,
        at: Vec3,
        velocity: Vec3,
        model: Option<u32>,
        stuck: bool,
        blast: Option<Blast>,
        timer: f32,
        mine: Option<Mine>,
        /// Its pull while it flies ([`m2_engine::physics::thrown_gravity`]).
        fall: f32,
    },
}

/// A proximity mine's arming and reach.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mine {
    arm: f32,
    reach: f32,
    life: f32,
    blast: Option<Blast>,
    /// What it becomes once armed (`Proximity Mine (Planted)`).
    planted: u32,
}

/// What she asks of her weapons this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trigger {
    /// Fire held.
    pub fire: bool,
    /// Change the rifle's clip.
    pub reload: bool,
    /// Aim held.
    pub aim: bool,
    pub throw: bool,
    /// The throw button still down: a grenade in hand is held ready
    /// until it comes up ([`crate::player::Player::grab_step`]).
    pub throw_held: bool,
    /// A melee bash.
    pub melee: bool,
    pub select: Option<Weapon>,
    /// Change which explosive she throws (grenades, C4, mines).
    pub next_explosive: bool,
    /// Set off her C4.
    pub detonate: bool,
    /// The d-pad's up or down in a vehicle: the HUD's counters shown
    /// (the 360's `ShowAllCounters`); it moves her to no other seat.
    pub seat: bool,
    /// The support keys, up and down: the support menu opens, or its
    /// line moves ([`crate::support`]).
    pub support: bool,
    pub support_down: bool,
    /// The PDA key: the PDA opens or closes.
    pub pda: bool,
}

impl Trigger {
    /// What of it she may do in the action she is in, `may_fire` saying
    /// whether that lets her weapons fire ([`Player::lets_fire`]): without
    /// it nothing to fire, throw or set off. The trigger counts as up, so
    /// running fire stops, and still held it is a new pull once she may.
    ///
    /// From the 360 code: the on-foot input (0x824333E0) reads the
    /// action's third word in the human state table (+0x1E, at 0x824335A8)
    /// each frame. Not `TRUE`, it skips the whole block of the gun's
    /// trigger (0x824350F0, launchers too) and of the thrown weapon's
    /// button (0x82435940: grenades, designators and the C4's detonator),
    /// and stops a gun that is firing (0x824336D0).
    /// The gun's block goes by the pad's held mask, so a trigger held
    /// through a jump starts an automatic gun again on her feet; that a
    /// semi-automatic one fires again too is inferred. The thrown
    /// weapon's goes by the pressed mask: a press in the air is lost.
    ///
    /// What is under way as such an action begins is
    /// [`Combat::cut_in_hand`]'s.
    ///
    /// Left as they are here, unlike there: the weapon switch, which the
    /// same flag holds off (it skips the swap at 0x824356DC and the
    /// putting away at 0x82435CCC), and the reload an empty gun starts by
    /// itself (inside the gun's block). The reload button is handled
    /// before those blocks (0x82434F94), without a look at the flag; aim
    /// and bash were not traced.
    fn in_action(self, may_fire: bool) -> Self {
        if may_fire {
            return self;
        }
        Self {
            fire: false,
            throw: false,
            detonate: false,
            ..self
        }
    }

    /// What of it she may do with her weapons away (swimming, or put away
    /// by the scripts): set off her C4, and the support menu and PDA,
    /// which are no weapon's; nothing to fire, aim, reload, throw, bash or
    /// pick.
    ///
    /// From samples (the on-foot action table): the `Swim` stance has rows
    /// for `TriggerDetonator`, `VerifyCamera`, `Grapple`, `Dive`,
    /// `EnterSwim`, `Idle`, `Die` and `dead` and four unnamed actions, and
    /// none for firing, aiming, reloading, throwing or a bash. That the
    /// support menu and PDA stay open to her is inferred: they play no
    /// clip of the table's.
    pub fn weapons_away(self) -> Self {
        Self {
            detonate: self.detonate,
            support: self.support,
            support_down: self.support_down,
            pda: self.pda,
            ..Self::default()
        }
    }
}

/// The game's effect templates the fight's own fire and smoke set off,
/// where no template of the fight's says which (names from the template
/// database; which source shows which is chosen by name: invented). A
/// blast from an explosion template shows that template's own.
pub mod fx {
    /// A blast with no template (a barrel, a mine's chain).
    pub const GRENADE: &str = "Explosion (Grenade)";
    /// The satellite-guided bomb, and an air strike's big blasts.
    pub const BOMB: &str = "Explosion (Airstike Bomb)";
    /// An air strike's small blasts.
    pub const BOMBLET: &str = "Explosion (Cluster Bomblet)";
    /// The bomb's final strike.
    pub const FINAL: &str = "Explosion (Smart Bomb)";
    /// The launcher's back-blast and flash.
    pub const BACK_BLAST: &str = "global_particle_muzzleflash_rpg";
    /// A rocket's trail.
    pub const ROCKET: &str = "RPG Rocket";
    /// What stands in for a thrown beacon or flare, which the port doesn't
    /// draw (invented: on the 360 neither smokes red). A smoke's own
    /// colour is the scripts' ([`MARKER_SMOKES`]).
    pub const MARKER: &str = "FlareSmoke";
    /// The marker smokes: `MrxSupportDesignatorSmoke`'s colours (red for
    /// strikes and whatever names none, green for the munitions pickup,
    /// light blue for deliveries and transit; it never asks for yellow),
    /// and what each leaves where a call is refused.
    pub const MARKER_SMOKES: [&str; 8] = [
        "global_particle_flaresmoke",
        "global_particle_flaresmoke_green",
        "global_particle_flaresmoke_lightblue",
        "global_particle_flaresmoke_yellow",
        "global_particle_flaresmoke_fail",
        "global_particle_flaresmoke_green_fail",
        "global_particle_flaresmoke_lightblue_fail",
        "global_particle_flaresmoke_yellow_fail",
    ];
    /// A wrecked vehicle burning.
    pub const WRECK: [&str; 2] = [
        "global_particle_firemediumsmoke_vehicle_box_flame",
        "global_particle_firemediumsmoke_smoke_vehicle",
    ];
    /// A barrel or a bomb's fire burning on.
    pub const FIRE: [&str; 2] = [
        "global_particle_firesmall",
        "global_particle_firesmall_smoke",
    ];
    /// A supply crate broken open.
    pub const CRATE: &str = "global_particle_impact_wood";
}

/// A thrown marker smokes from this long after it leaves her hand until
/// this long, seconds, a puff every [`MARKER_PUFF`].
const MARKER_SMOKE: (f32, f32) = (1.0, 30.0);
const MARKER_PUFF: f32 = 0.3;

/// A thrown grenade's velocity after it touches a surface of `normal`:
/// with no restitution ([`THROWN_FRICTION`]'s note) the speed into the
/// surface is lost, and friction takes up to [`THROWN_FRICTION`] times
/// that speed off the speed along it (Coulomb's rule on the contact
/// impulse; inferred for Havok's solver). Moving away, it is unchanged.
fn touch(velocity: Vec3, normal: Vec3) -> Vec3 {
    let into = velocity.dot(normal);
    if into >= 0.0 {
        return velocity;
    }
    let along = velocity - normal * into;
    let speed = along.length();
    if speed <= 0.0 {
        return Vec3::ZERO;
    }
    along * ((speed + THROWN_FRICTION * into).max(0.0) / speed)
}

/// A thrown designator handed her (a smoke grenade): what she holds and
/// what the HUD's explosives box says of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Smoke {
    /// Its weapon template's name (`"Smoke Designator"`).
    pub name: String,
    /// In her hand from the grab to the release: its ammunition's model,
    /// on its `bCook` hand's attach point, as every thrown weapon's
    /// (`Thrown_SpawnInHand` 0x8227F1C8).
    pub item: HeldItem,
    /// Its `WeaponUI` icon.
    pub icon: Option<u32>,
    /// How many the scripts gave her with it (`Weapon.SetReserveAmmo`).
    pub rounds: u32,
}

impl Smoke {
    /// Designator weapon `name`, as its template `t` says.
    pub fn of(name: &str, t: Option<&Throwable>) -> Self {
        Self {
            name: name.to_owned(),
            item: HeldItem {
                what: Flying::Charge(t.and_then(|t| t.ammo.model.or(t.model))),
                left: t.is_some_and(|t| t.cook),
            },
            icon: t.and_then(|t| t.icon),
            rounds: 1,
        }
    }
}

/// A designator she threw: thrown as a grenade is, it lands, slides to
/// rest, and never goes off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thrown {
    pub guid: Option<u32>,
    pub at: Vec3,
    velocity: Vec3,
    pub age: f32,
    /// The scripts have been told it lies still.
    pub settled: bool,
    /// It is a smoke: it smokes when the scripts say and in their colour
    /// ([`Combat::marker_smokes`]), not as [`fx::MARKER`].
    pub smoke: bool,
    /// The smoke the scripts started on it (its template's name hash).
    pub smoking: Option<u32>,
}

#[cfg(test)]
impl Thrown {
    /// A smoke lying at `at`, object `guid` to the scripts.
    pub(crate) fn lying(guid: u32, at: Vec3) -> Self {
        Self {
            guid: Some(guid),
            at,
            velocity: Vec3::ZERO,
            age: 4.0,
            settled: true,
            smoke: true,
            smoking: None,
        }
    }
}

/// A rider of an AI vehicle her rounds can strike ([`Combat::rider_spots`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiderSpot {
    /// Index into the scene's vehicles; `usize::MAX` on a prop.
    pub vehicle: usize,
    /// A gunner on an emplaced gun: the gun's entity and his guid.
    pub prop: Option<(u32, u32)>,
    pub seat: u32,
    /// Their seat clip's origin on the seat, with the vehicle's turn: taken
    /// as their phantom's frame (inferred).
    pub frame: Mat4,
    /// Their body in that frame.
    pub body: m2_engine::weapons::SeatedBody,
    pub hp: f32,
    /// Their seat is `bIsRiderVulnerable`: their body stays in the world,
    /// and a round meets it there as it meets a person on foot
    /// ([`exposed_rider_hit`]).
    pub exposed: bool,
}

/// The nearest exposed rider's body (a `bIsRiderVulnerable` seat's) a
/// round flying `dir` from `from` meets within `reach`: its index in
/// `spots` and the distance.
///
/// From the 360 code: on sitting, a rider's bodies are taken out of the
/// physics world (0x822A0958 deactivates them, 0x821819E8 removes each)
/// unless the seat is `bIsRiderVulnerable` (its `SeatParameters` bit 23);
/// left in, the rider's phantom is struck by a round's cast as any
/// person's is, whatever the vehicle's armour, where a round that strikes
/// the hull goes on into it only by `Hit_Apply`'s rule (0x8228BFA8:
/// [`m2_engine::weapons::goes_into_vehicle`], a `Bullet` into a `Car`
/// only). So a tank's exposed gunner (the ZTZ98's and M1A2's
/// `0xb7b967d0` seat, `bIsRiderVulnerable`) is shot off his gun by a
/// rifle, which the hijack waits on ("Kill gunner to hijack tank").
/// The rider's body is the seated phantom's capsule
/// ([`m2_engine::weapons::SeatedBody`]) in their seat clip's frame
/// (inferred as the phantom's).
fn exposed_rider_hit(
    spots: &[RiderSpot],
    from: Vec3,
    dir: Vec3,
    reach: f32,
) -> Option<(usize, f32)> {
    spots
        .iter()
        .enumerate()
        .filter(|(_, r)| r.exposed && r.hp > 0.0)
        .filter_map(|(k, r)| {
            let (a, seg, radius) = r.body.at(r.frame);
            let s = ray_capsule(from, dir, a, seg, radius)?;
            (s <= reach).then_some((k, s))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// What `GuiReticleUpdate` multiplies the spread by (360 0x820F8C40).
const RETICLE_SPREAD: f32 = 1.8;
/// How far along a seat's weapon the reticle looks for what it is on,
/// metres (360 code, 0x8234E060).
const SEAT_AIM_REACH: f32 = 500.0;

/// The fight's state.
#[derive(Debug)]
pub struct Combat {
    pub hp: f32,
    /// Her health when whole: her hero template's `Health` (Mattias
    /// 120, Jennifer and Chris 100).
    pub max_hp: f32,
    pub weapon: Weapon,
    /// Seconds she stays down.
    pub down: f32,
    /// The scripts made her invincible (while the screen fades, at the
    /// fanfare): nothing hurts her.
    pub invincible: bool,
    /// The hijack scripts hold her invincible (`Object.SetInvincible`,
    /// reason "Hijack"). They run in a script host of their own
    /// ([`crate::hijack`]), so theirs is kept apart from
    /// [`Self::invincible`]: neither host's release ends the other's
    /// hold, as the 360 keeps a bit a reason (0x8228C880).
    pub hijack_invincible: bool,
    /// The vehicle (its place among the scene's) they hold so too.
    pub hijack_vehicle: Option<usize>,
    /// The seat she rides in is `bIsPlayerVulnerable`: riding, she is hurt
    /// only then ([`Combat::seat_shields_her`]). Set by the game each step.
    pub her_seat_vulnerable: bool,
    /// Knocked down: lying limp until she gets up ([`KnockedHer`]).
    pub knocked: Option<KnockedHer>,
    /// Buildings come down since the last step, by their world boxes, for
    /// whom they catch ([`Combat::collapse_catches`]).
    /// And whether another's strike brought them down.
    collapses: Vec<(CollapseBox, bool)>,
    /// Her template's `TossGetupSeconds`
    /// ([`m2_engine::melee::TOSS_GETUP_SECONDS`] without one).
    pub toss_getup: f32,
    /// Vehicles that ran into her, and the health they took.
    pub run_overs: (u32, f32),
    /// Her bumps into moving props hard enough to hurt her, to be taken
    /// with the vehicles' ([`bumped_her`](Self::bumped_her)): damage and
    /// where.
    bumps_her: Vec<(f32, Vec3)>,
    /// The scripts keep her from dying (`Player.SetHealthClamp`): her
    /// health stops at [`CLAMP_FLOOR`] for their survival system.
    pub health_clamp: bool,
    /// Put out of a sunk vehicle with no health left ([`Self::sank_out`]):
    /// she dies at the next step.
    sank_dead: bool,
    /// Her survival mode (`Player.SetSurvivalMode`, the player's +0x170 in
    /// the 360 code, 0x8243AED8): on when the clamp catches a hit that
    /// would have taken her under its floor, or when the scripts turn it
    /// on; while on, hits from someone do [`SURVIVAL_DAMAGE`].
    pub survival: bool,
    /// Whether her survival mode beats the screen (the player's +0x188,
    /// 0x8243AED8): set with each change of the mode, true from the clamp
    /// and unless the scripts' `Player.SetSurvivalMode` gives false.
    pub survival_beat: bool,
    /// A second player has joined (the clamp's floor is lower).
    pub coop: bool,
    /// Seconds into the survival beat (the player's +0x184), and the
    /// value it last left (+0x638 of her camera slot, -0.1 times the beat;
    /// what reads it is not known).
    beat: f32,
    beat_left: f32,
    /// The motion blur's velocity multiplier this frame ([`MOTION_BLUR`],
    /// beating up to 2.5 in survival mode).
    pub motion_blur: f32,
    /// The scripts heal her (the hero script's timers), not the fight.
    pub scripted_health: bool,
    /// She just got back up after going down (taken by the mission).
    pub revived: bool,
    /// She just died with the scripts running (taken by the mission,
    /// which tells them: [`crate::death`]).
    pub died: bool,
    /// The scripts' revive (`Object.Revive`) came: her health, for the
    /// next tick to stand her up with.
    pub revive_hp: Option<f32>,
    /// A script fanfare waits for her answer: the wait for the scripts'
    /// revive ([`crate::death::SCRIPTS_WAIT`]) stands meanwhile.
    pub fanfare_waiting: bool,
    /// Damage to deal her at the next step through the health change
    /// (`--hurt`, `--death-check`): her floor, the scripts' clamp and her
    /// death apply as to any hit's.
    pub pending_hurt: Vec<f32>,
    /// Who stood her up after her last death: `Some(true)` the scripts'
    /// revive, `Some(false)` the alpha's own fallback ([`crate::death`]).
    pub revived_by_scripts: Option<bool>,
    /// The scripts keep her from dying (`Object.SetUnkillable`): her
    /// health stops at [`crate::npc::UNKILLABLE_FLOOR`].
    pub unkillable_her: bool,
    /// Vehicles the scripts keep from being wrecked
    /// (`Object.SetUnkillable`: the PMC's support planes), by guid: their
    /// health stops at [`crate::npc::UNKILLABLE_FLOOR`].
    pub unkillable: std::collections::HashSet<u32>,
    /// The scripts keep her from firing (`Human.SetFireLock`: the
    /// shooting gallery before its start). From the 360 code (0x82325498):
    /// a bit of the person's own, and locking stops a shot under way.
    pub fire_lock: bool,
    /// The scripts keep her from looking through a scope
    /// (`Player.SetScopeEnabled(p, false)`, held while any of them asks).
    /// From the 360 code (0x82340030): a count on the player, and turning
    /// it off drops a scope that is up.
    pub scope_off: bool,
    quiet: f32,
    /// Seconds until her next heal tick ([`REGEN_AFTER`]).
    heal_wait: f32,
    reload: f32,
    /// Seconds until a tank's machine gun fires again.
    mg_reload: f32,
    /// The burst she is firing from an emplaced gun, for the log: when it
    /// began and its last round went ([`Combat::clock`]), and its rounds
    /// between (start, rounds, last).
    manned_run: Option<(f32, u32, f32)>,
    /// Seconds until a bomb bay drops again.
    bomb_reload: f32,
    /// Bombs dropped from a bomb bay, for the log.
    pub bombs_dropped: u32,
    /// What her shots have added to her gun's cone
    /// ([`m2_engine::weapons::Bloom`]).
    bloom: m2_engine::weapons::Bloom,
    /// Seconds until the grenade she is throwing leaves her hand.
    throw_in: Option<f32>,
    /// Seconds until the blow she is bashing with lands, and whether low.
    bash_in: Option<(f32, bool)>,
    projectiles: Vec<Projectile>,
    /// Rounds drawn on their way ([`Tracer`]).
    tracers: Vec<Tracer>,
    /// Effects with their seconds left and lifetime.
    pub effects: Vec<(Effect, f32, f32)>,
    /// The game's own effects set off since the scene last took them
    /// ([`GameFx`]).
    pub game_fx: Vec<GameFx>,
    /// The fires burning ([`m2_engine::fire`]): the objects with an
    /// `Ignitor` that the effects set off brought into being.
    pub ignitors: m2_engine::fire::FireAreas,
    /// Template ids by their names' hashes, for the effects named so.
    fire_by_hash: Option<std::collections::HashMap<u32, u32>>,
    /// Every gun's shots' sound set and muzzle flash, by template (for
    /// the guns people carry, [`arm`](Self::arm)).
    feels: std::collections::HashMap<u32, Feel>,
    /// Every gun's round, by its template (a tank gun's shell,
    /// [`arm`](Self::arm)).
    shells: std::collections::HashMap<u32, m2_engine::weapons::Ammo>,
    /// Sounds made since the last call to [`take_sounds`](Self::take_sounds).
    sounds: Vec<Sound>,
    /// Wrecks smoke: (vehicle index, seconds to the next puff).
    wrecks: Vec<(usize, f32)>,
    /// Seconds to the next keeping-up of vehicles' parts' effects.
    part_fx_next: f32,
    /// What happened to her since [`take_remarks`](Self::take_remarks).
    remarks: Vec<Remark>,
    /// How worn she is, for her pain lines.
    health_stage: m2_engine::chatter_lines::HealthStage,
    /// People shot and blasts set off, for the screenshot check.
    pub hits: u32,
    /// The engine's random numbers a knockdown's length is spread by
    /// ([`melee::knockdown_seconds`](m2_engine::melee::knockdown_seconds)):
    /// the stream at `0x82B5E588`, from its start-up seed.
    knock_rng: m2_game::script_math::EngineRng,
    pub blasts: u32,
    /// The effects that are explosions, by name hash: their `Radius` and
    /// `MaxForce` (a wreck's blast, [`Combat::her_vehicle_wrecked`]).
    pub blast_effects: std::collections::HashMap<u32, (f32, f32)>,
    /// Put out of a vehicle that died under her, watched until she is up
    /// ([`DeathExit`]).
    death_exit: Option<DeathExit>,
    /// The last such, once she is up again (`--wreck-rider-check`).
    pub death_exit_done: Option<DeathExit>,
    /// Blasts gone off since the last step (centre, radius, force), for
    /// the foliage pool ([`m2_engine::foliage_push::BlastSource`]).
    pub foliage_blasts: Vec<(Vec3, f32, f32)>,
    /// The effect templates that go off as blasts, by name hash: their own
    /// `Explosive` and their `PhysicalLink`s' (each with the link's
    /// offset). A vehicle part's state that starts one sets them all off
    /// ([`Combat::part_blasts`]).
    pub wreck_blasts: std::collections::HashMap<u32, Vec<(Vec3, Blast)>>,
    /// The templates of the blasts part states have set off, in order
    /// (`--wreck-blast-check`'s).
    pub part_blasts_fired: Vec<u32>,
    /// A vehicle to wreck in the next step, after that step's part blasts
    /// ([`Self::wreck_now`]): as damage wrecks it mid-step.
    wreck_due: Option<usize>,
    /// The last wreck's speed right after its death launch
    /// (`--wreck-blast-check` judges its blasts' change from it).
    pub launched: Option<Vec3>,
    /// The vehicle she was put out of as it was wrecked: its own blasts
    /// spare her ([`Combat::her_vehicle_wrecked`]).
    rider_of: Option<usize>,
    /// Set while the blasts of the wreck she was put out of go off.
    spare_her: bool,
    /// The next blast's arc and facing (degrees, a heading), for one that
    /// reaches only ahead of it: a muzzle blast ([`Feel::flash_blast`]).
    blast_cone: Option<(f32, f32)>,
    /// Muzzle blasts the shots set off, to go off on the next step: each
    /// flash's blast, the muzzle and the shot's heading.
    muzzle_blasts: Vec<(Blast, Vec3, f32)>,
    /// Where the last one went off, and what it pushes what it breaks
    /// with, where known.
    pub last_blast: Option<Vec3>,
    pub last_push: Option<m2_engine::durability::BlastPush>,
    /// Where blasts went off in the last step.
    pub went_off: Vec<Vec3>,
    /// Which blast each of [`went_off`](Self::went_off) was, where known
    /// (the world wears by its template's own `Explosive` and column).
    pub went_off_as: Vec<Option<Blasted>>,
    /// The island's explosives whose models enter a state this step, to
    /// show what it starts: (placed object, state name hash).
    pub explosive_states: Vec<(usize, u32)>,
    /// Blows and rounds that struck the world in the last step.
    pub struck: Vec<Strike>,
    /// Rounds she has picked up, for the HUD's counters.
    pub picked: Picked,
    /// What she carries in the launcher's place, which the launcher key
    /// takes up: the RPG in free play; nothing at the first contract's
    /// start, where she lands with the carbine alone (the footage: nothing
    /// on her back, only "Carbine" in the weapon box) until the supply
    /// crate's grenade launcher.
    pub second: Option<Weapon>,
    /// The grenade launcher's rounds, while she carries one.
    pub launcher_rounds: Option<Rounds>,
    /// Her rifle, and its rounds; it is her own (her template's), not
    /// one the scripts handed her.
    pub rifle: Rifle,
    pub own_rifle: bool,
    /// She was handed a launcher and no gun for the rifle's place
    /// ([`Combat::scripted_gun`]): `rifle` is not hers.
    no_rifle: bool,
    /// The contract's scripts have handed her her weapons or their
    /// reserves (`Command::Loadout`, `Command::Reserve`): what she carries
    /// to throw is theirs, not her template's.
    pub scripted_loadout: bool,
    /// What blasts do to her, of their damage.
    pub hero_damage: HeroDamage,
    pub rifle_rounds: Rounds,
    /// Seconds until the rifle's new clip is in, while she changes it.
    changing: Option<f32>,
    /// Grenades she has to throw.
    pub grenades: u32,
    /// She holds the satellite designator instead of her weapon
    /// ([`crate::support`]).
    pub designator: bool,
    /// She holds a designator to throw (a support call's smoke grenade,
    /// `Airstrike.EquipDesignator`): the throw key throws it in place of
    /// a grenade.
    pub to_throw: bool,
    /// Why her empty rifle's reload is held back while she pulls the
    /// trigger, as last logged ([`reload_held_back`]).
    pub held_back: Option<&'static str>,
    /// A grenade is in her hand, waiting on the button to come up
    /// ([`crate::player::Player::start_grab`]).
    pub grab_pending: bool,
    /// Her detonate clip plays: the charges go off at its `fireweapon`
    /// event ([`crate::player::Player::start_detonate`]).
    detonate_pending: bool,
    /// Designators thrown: the scripts' guid once they have it, where it
    /// is, how it flies and seconds since it left her hand.
    pub thrown: Vec<Thrown>,
    /// Her C4 lying out as objects of the scripts' world: guid by its
    /// number ([`Combat::charges_lying`]).
    pub charge_guids: std::collections::HashMap<u32, u32>,
    /// The thrown designator the scripts last handed her
    /// ([`Self::to_throw`]).
    pub smoke: Option<Smoke>,
    /// The next throw is the designator's.
    throwing_designator: bool,
    /// The explosive in her hand, from her clip's `createexplosiveprop`
    /// until it is thrown ([`HeldItem`]).
    held_item: Option<HeldItem>,
    /// The throw under way, for its check line at the release
    /// ([`ThrowWatch`]).
    throw_watch: Option<ThrowWatch>,
    /// The explosive she is throwing is still to be taken from her stock:
    /// the 360 takes it as it appears in her hand ([`HeldItem`]).
    ammo_due: bool,
    /// The last rocket: from the launcher, towards what the crosshair was on.
    pub last_launch: Option<(Vec3, Vec3)>,
    /// Blasts about to go off (something explosive destroyed): where,
    /// seconds left, and the blast its template leaves (none: the old
    /// blast, [`Combat::explode`]).
    /// And whether it is held against her ([`Combat::by_another`]).
    fuses: Vec<(Vec3, f32, Option<Blast>, bool)>,
    /// Spent explosives burning: where, how big, seconds left, seconds to
    /// the next flame.
    fires: Vec<(Vec3, f32, f32, f32)>,
    /// The gun in the launcher's place, as its template says (what
    /// [`second`](Self::second) names).
    pub launcher: Rifle,
    /// The guns as the templates give them that the alpha hands out by
    /// kind: the first contract's carbine, the RPG, the grenade launcher.
    pub carbine: Rifle,
    pub rpg: Rifle,
    pub gl: Rifle,
    /// The game's damage table: what each kind of round and blast does to
    /// people and vehicles.
    pub damage_table: Option<DamageTable>,
    /// The decal manager's decals cut into the world
    /// ([`m2_engine::decals`]; made in [`crate::game`]'s `hit_world`).
    pub decals: m2_engine::decals::Decals,
    /// Started window spawners' decals to cut: spawn place, rotation and
    /// owner entity ([`m2_engine::decals::window_decal`]).
    pub window_decals: Vec<(Vec3, m2_math::glam::Quat, u32)>,
    /// The loose pieces' `Crusher` `DamageModifier`s as first asked
    /// ([`Combat::limp_crushes`]; 1 for a piece that has none).
    pub debris_crushers: std::collections::HashMap<m2_engine::DebrisId, f32>,
    /// The particle table: what a hit throws up by what it struck and
    /// how ([`m2_engine::tuning::KeyTable`]).
    pub particle_table: Option<m2_engine::tuning::KeyTable>,
    /// Pairs of vehicles body to body last tick ([`Combat::vehicle_crashes`]):
    /// a crash is counted as they meet, not while they stay pressed together.
    pub bumping: std::collections::HashSet<(VehicleId, VehicleId)>,
    /// The vehicles touching statics last tick, and what ([`Combat::world_crashes`]).
    pub bumping_statics: std::collections::HashSet<(VehicleId, m2_engine::StaticKey)>,
    /// What the next collision event of each of these vehicles is
    /// multiplied by, once (the 360's Havok property 0x2006: a car the
    /// winch let go of, [`m2_engine::winch::DROP_CRASH_SCALE`];
    /// [`Combat::mark_dropped`]).
    pub crash_scale: std::collections::HashMap<VehicleId, f32>,
    /// Each vehicle's turrets' motion between steps, by its index in the
    /// scene's vehicles ([`crate::scene::TurretMotion`]).
    pub turret_motion: std::collections::HashMap<usize, crate::scene::TurretMotion>,
    /// The thrown weapons she can carry, as their templates say: the
    /// grenade, C4 and the proximity mine; which she throws, and how many
    /// C4 charges and mines she has (grenades are
    /// [`grenades`](Self::grenades)).
    pub throwables: Vec<Option<Throwable>>,
    pub explosive: usize,
    pub charges: u32,
    pub mines: u32,
    /// The C4 and the mines are among her weapons, with any left or none
    /// ([`Combat::carry_thrown`]).
    carried: [bool; 2],
    /// The last charge's number ([`Combat::charges_lying`]).
    charges_thrown: u32,
    /// Her armed mines are the scripts' (`proximitymine` sets them off):
    /// they no longer go off here on reach ([`Combat::mines_planted`]).
    pub scripted_mines: bool,
    /// Her armed mines as objects of the scripts' world: guid by number.
    pub mine_guids: std::collections::HashMap<u32, u32>,
    /// Fire was held last tick (a one-shot-a-pull gun fires again only
    /// once it is let go). After the tick, this tick's: her gunner's
    /// seat idle reads it for its firing layer
    /// ([`m2_engine::seat_aim::SeatIdle::layers`]).
    pub fire_held: bool,
    /// The mounted weapons whose trigger she held last frame, by the button
    /// or switch that fires them (0 the seat's first, 1 its second): the
    /// vehicle and armed seat, or `usize::MAX` and the emplaced gun. The
    /// wait carried from frame to frame is each weapon's own on the 360
    /// (its state's +0x2C, 0x8227F958), so a pull starts anew with a change
    /// of weapon, seat or gun though her finger stays down.
    mount_held: [Option<(usize, usize)>; 2],
    /// Soldiers' rounds that went on into the car she drives and hit her.
    pub into_her_car: u32,
    /// The riders seated in AI vehicles near her, as drawn
    /// ([`crate::hijack::Rider`]): vehicle, seat (name hash), where their
    /// seat clip's origin is (world), and the health they have left
    /// (their template's `Health` to start). Kept by the hijacks' seating.
    pub rider_spots: Vec<RiderSpot>,
    /// Riders her rounds killed since the seating last read them: vehicle
    /// and seat. Their seat empties ([`crate::hijack::Hijacks::seat`]).
    pub rider_kills: Vec<(usize, u32)>,
    /// Gunners of emplaced guns killed since then: his guid, and whether
    /// she did it.
    pub gunner_kills: Vec<(u32, bool)>,
    /// A homing launcher's lock: on which vehicle, and for how long.
    pub lock: Option<(VehicleId, f32)>,
    /// In a vehicle: which of its seats with weapons she rides in (0 the
    /// driver's), and how many rounds its weapons have fired, to fire
    /// from their hardpoints in turn.
    pub seat: usize,
    /// In a vehicle: which of its guns Fire fires, 0 its main gun (a
    /// tank's cannon) and 1 its machine gun, chosen with the weapon
    /// switch (Tab, the wheel) as the game's tank controls do
    /// (`Switch_Primary`).
    pub vehicle_gun: usize,
    /// Whether her ammunition is endless (the infinite ammo cheat), so that
    /// a vehicle's empty weapon reloads at her next pull (0x8227F600).
    pub endless_ammo: bool,
    ripple: usize,
    /// Rounds launched from vehicles' mounts so far ([`Look::id`]).
    mount_launches: u32,
    /// Seconds until each gunner riding with her fires again
    /// ([`Combat::gunners_fire`]).
    /// The armies' vehicles' armed seats ([`crews_fire`](Self::crews_fire)),
    /// by vehicle and seat.
    crews: std::collections::HashMap<(usize, usize), CrewGun>,
    /// A crew's gun, not hers, is firing.
    crew_firing: bool,
    /// The homing a crew's next missile flies by (its gun's lock).
    crew_homing: Option<crate::homing::Homing<Guide>>,
    /// The wire-guided (TOW) mounts' guidance, by vehicle and armed seat
    /// ([`crate::homing::Wire`]).
    wires: std::collections::HashMap<(usize, usize), crate::homing::Wire>,
    /// The locks on her vehicle as she hears them, the vehicle they are
    /// for, and lockers numbered so far ([`crate::homing`]).
    warnings: crate::homing::Warnings,
    /// What the scripts hear of those locks ([`crate::homing::ScriptSide`]).
    pub scripts: crate::homing::ScriptSide,
    warned: Option<VehicleId>,
    lockers: u32,
    /// What homing weapons see of each template (`HomingTarget`).
    homing_targets: Vec<m2_engine::weapons::HomingTarget>,
    /// Debug (`--homing-check`): her vehicle shows ground and air
    /// signatures of 1, whatever its template says.
    pub homing_check: bool,
    /// Homing shots fired at her vehicle once locked (soldiers' and
    /// crews'), for the `--homing-check` log.
    pub homing_fired: u32,
    /// Homing missiles burst by their proximity radius (0x82293280), for
    /// the `--homing-check` log.
    pub homing_bursts: u32,
    gunner_wait: Vec<f32>,
    /// Each such gunner's fire cycle ([`gunner_pulls`]).
    gunner_cycle: Vec<m2_engine::weapons::FireCycle>,
    /// Whether each gunner's cycle had the trigger pulled when last
    /// asked: on its going off, the gunner lets go ([`Sound::TriggerUp`]).
    gunner_pulled: Vec<bool>,
    /// Each such gunner's clip ([`m2_engine::weapons::AiClip`]).
    gunner_clips: Vec<m2_engine::weapons::AiClip>,
    /// How far each such gunner's aim has wandered.
    gunner_wander: Vec<AimWander>,
    /// Each fighting template's `Accuracy` and `Honorable`, by name, lower
    /// case ([`m2_engine::world::Templates::fighter_aims`]): what a
    /// vehicle's riders aim by.
    pub rider_aims: std::collections::HashMap<String, (f32, f32)>,
    /// What AI pilots ask their guns to fire at this frame
    /// ([`crate::gunships`]), her camera's eye and heading then (for
    /// [`Combat::pilots_fire`]'s view check), and each such gun's timers.
    pub pilot_shots: Vec<crate::gunships::Shot>,
    /// What the scripts' orders have the crews of vehicles attack, by the
    /// vehicle's guid, one for each of its riders with such an order
    /// ([`crate::orders`]).
    pub ordered: std::collections::HashMap<u32, Vec<crate::orders::Target>>,
    pub pilot_view: Option<(Vec3, Vec3)>,
    pilot_guns: std::collections::HashMap<(usize, usize), PilotGun>,
    /// Each vehicle weapon's cone past its `ScatterMin` (by vehicle, seat,
    /// weapon and which of those coupled there it is) and when it last
    /// fired, on [`Combat::clock`]: every gun's rounds widen and settle its cone as hers do (0x82283A10,
    /// 0x8227F7A8), settled here as it next fires.
    mount_blooms:
        std::collections::HashMap<(usize, usize, usize, usize), (m2_engine::weapons::Bloom, f32)>,
    /// Seconds of fighting so far.
    clock: f32,
    /// Log every vehicle round's aim, stray, cone and impact (checks).
    pub log_rounds: bool,
    /// The last vehicle round's cone and angle off its aim, degrees
    /// ([`Combat::mount_stray`]), for that log.
    last_stray: (f32, f32),
    /// Rounds those guns fired (pilots' and gunners'), and seconds to
    /// the next log line of them.
    pilot_rounds: [u32; 2],
    /// Shots their fire control called for that an empty clip held back.
    pilot_dry: u32,
    pilot_log: f32,
    /// Rounds those gunners have fired, all told (logged by checks).
    pub gunner_rounds: u32,
    seed: u64,
    /// What she has fired, for the HUD's ammo counters.
    pub fired: Fired,
    /// The times she asked to see her ammo (reload, a weapon switch):
    /// the HUD shows both ammo boxes for each.
    pub ammo_shown: u32,
    /// How many times all the HUD's counters have been asked up (see
    /// [`crate::gamehud::SHOW_ALL_COUNTERS`]).
    pub counters_shown: u32,
    /// Every shot fired, by its gun's sound set (0: none) and whether the
    /// hero fired it, and the muzzle flashes drawn as the game's effect
    /// and as the alpha's own: for the run's log.
    pub shots: std::collections::BTreeMap<(u32, bool), u32>,
    /// The people other than the hero who fired, by sound set: their
    /// numbers (which pick their variant of the shot), for the log.
    pub shooters: std::collections::BTreeMap<u32, std::collections::BTreeSet<u32>>,
    pub flashes: (u32, u32),
    /// Spent cases thrown out (each its gun's `ShellEjectTemplate`).
    pub cases: u32,
    /// Rounds that struck the world and threw up an impact: the one
    /// their surface's word names, or the generic one standing in
    /// ([`m2_engine::surface::bullet_impact`]).
    pub impacts: (u32, u32),
    /// Of those named, how many the particle table decided.
    pub table_impacts: u32,
    /// Every new meeting of a vehicle with another or with a static this
    /// tick, damaging or not, for its sound ([`Contact`]).
    pub contacts: Vec<Contact>,
    /// Crashes this step, each where and its size
    /// ([`m2_engine::durability::crash_size`]), for the AI's stimuli.
    pub crashes: Vec<(Vec3, f32)>,
    /// Vehicles wrecked this step, by scene number, for the AI's death
    /// stimuli ([`crate::npc::People::vehicle_destroyed`]).
    /// With whether what wrecked it was hers ([`Combat::remark_wreck`]).
    pub wrecked_now: Vec<(usize, bool)>,
    /// Every round that struck something this tick, for its sound
    /// ([`Hit`]).
    pub hit_events: Vec<Hit>,
    /// Every melee blow that landed this tick, for its sound ([`Blow`]).
    pub blows: Vec<Blow>,
    /// The template of the round being fired (its ammunition's, or the
    /// gun's where only that is known; 0 none): what [`Hit::round`]
    /// names.
    firing: u32,
    /// Vehicle-against-vehicle contacts heard with a cue, all told (for
    /// `--impact-check`).
    pub vehicle_contacts_heard: u32,
    /// Those impacts by template.
    pub impact_kinds: std::collections::BTreeMap<&'static str, u32>,
    /// What the fighting has come to (for checking).
    pub tally: Tally,
    /// Hurts since [`take_hurts`](Self::take_hurts): damage and where
    /// from, for the HUD.
    hurts: Vec<(f32, Option<Vec3>)>,
    /// The emplaced gun she mans, if any ([`crate::placed`]): fire fires
    /// it, and nothing she carries.
    pub manned: Option<Manned>,
    /// Vehicles whose last hurt was hers (her rounds, blasts or car): a
    /// wreck of one is her deed for its faction's witnesses (the 360's
    /// death event names the killer, 0x8217D8A0).
    pub hurt_by_her: std::collections::HashSet<VehicleId>,
    /// Whose the vehicle damage dealt now is ([`Blame`]).
    blame: Blame,
    /// The harm dealt now is another's strike's ([`Combat::by_another`]).
    others_strike: bool,
    /// How many of [`game_fx`](Self::game_fx) were asked before it.
    others_from: usize,
    /// Vehicles whose last hurt was such a strike's: nor is what their
    /// wreck's blasts do hers.
    struck_by_others: std::collections::HashSet<VehicleId>,
    /// Where such strikes went off, for the scripts' targets they bring
    /// down (emptied by [`crate::mission`]).
    pub others_went_off: Vec<Vec3>,
    /// Those of [`game_fx`](Self::game_fx) such a strike set off, by index:
    /// the fires they light are not hers.
    others_fx: std::collections::HashSet<usize>,
    /// What such a strike's push threw, and seconds left in which whom it
    /// hits is not held against her ([`Combat::threw`]).
    others_threw: std::collections::HashMap<StaticKey, f32>,
    /// Where placed mines such a strike set off lie, and seconds left in
    /// which the explosion their script spawns there is not hers
    /// ([`Combat::others_mine`]).
    others_mines: Vec<(Vec3, f32)>,
    /// The cars lying on their roofs ([`Self::burn_upturned`]).
    on_roof: std::collections::HashMap<VehicleId, m2_engine::durability::OnRoof>,
    /// The scene vehicle she drives, set by the game before the crashes.
    pub driven: Option<usize>,
    /// Vehicles meeting at a crash's size or more since last taken: (the
    /// struck, the other, the size, where), for her deeds
    /// ([`m2_engine::infractions::crash_amount`]).
    pub meetings: Vec<(usize, usize, f32, Vec3)>,
}

/// Whose vehicle damage is: hers, not hers (the armies'), or left as the
/// vehicle last had it (burning down, its parts' blasts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Blame {
    #[default]
    Hers,
    NotHers,
    Keep,
}

/// An emplaced gun she mans (`Emplaced MG (VZ)`): its template's
/// `PhysicalLink`ed weapon (`Mounted Heavy MG (VZ)`) fired along the
/// crosshair, held within its `Turret`'s turn (`MinYaw`..`MaxYaw`,
/// `MinPitch`..`MaxPitch`, -90..90 and -20..30 degrees) from the way it
/// was placed facing.
#[derive(Clone, Debug, PartialEq)]
pub struct Manned {
    /// Its entity and template.
    pub entity: u32,
    pub template: u32,
    /// Where the gun turns: its place, raised to the barrel
    /// ([`MANNED_PIVOT`]), and the way it faces (yaw, radians; its
    /// model's +z).
    pub pivot: Vec3,
    pub facing: f32,
    /// How far it turns and tilts, radians.
    pub yaw: (f32, f32),
    pub pitch: (f32, f32),
    pub weapon: m2_engine::weapons::WeaponSpec,
    /// Rounds left: its clip and reserve clips together.
    pub rounds: u32,
    /// Its model and the hardpoint its weapon hangs from (its
    /// `PhysicalLink`'s), name hash.
    pub model: u32,
    pub hardpoint: u32,
    /// Where its rounds start, once its models are read: the hardpoint
    /// (world) and the weapon model's `Muzzle` node from its origin
    /// (weapon model space, +z along the barrel). `None` until then, or
    /// where either model lacks its node ([`MANNED_PIVOT`],
    /// [`MANNED_MUZZLE`]).
    pub barrel: Option<(Vec3, Vec3)>,
    /// Where she mans it: its seat's hardpoint ([`crate::placed::seat_points`]),
    /// else behind it ([`crate::placed::stand_behind`]).
    pub seat: Option<Vec3>,
    /// Its seat's `SeatLink` name, by which her seated clip and the
    /// seat's hardpoint are found as an AI gunner's are
    /// ([`crate::hijack::Hijacks::seat`]).
    pub seat_link: Option<u32>,
    /// Its turret, where its model has the bones its seat's `Turret`
    /// record names ([`MannedTurret`]).
    pub turret: Option<MannedTurret>,
}

/// The turret of an emplaced gun she mans: its `Turret` record's bones on
/// the gun's model ([`m2_engine::vehicle::Aimer`]), the model's nodes at
/// rest (node to model), and where it has got: yaw and pitch, radians,
/// from straight ahead.
///
/// From samples: the emplaced MG's (`Emplaced MG (VZ)`, model `df3b2fd1`)
/// record turns bone `c9f161f3` -90..90 degrees and tilts `5e99f424`
/// -20..30, each at most 120 degrees a second; the weapon's hardpoint
/// (`59db5579`) hangs under the tilting bone, the seat's (`1b8194a7`) off
/// the body, which stands. Inferred: her aim turns it as a vehicle's
/// rider's turns a vehicle's turret ([`m2_engine::vehicle::Aimer`]): the
/// engine's own turret update is not decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct MannedTurret {
    pub aimer: m2_engine::vehicle::Aimer,
    pub rest: Vec<Mat4>,
    pub aim: (f32, f32),
    /// Its pitch spring's rate ([`m2_engine::vehicle::pitch_spring`]).
    pub pitch_rate: f32,
    /// Its weapon's hardpoint node (index into the model's nodes) and the
    /// gun's place (position, rotation), for [`hardpoint`](Self::hardpoint).
    pub hardpoint: Option<(usize, Vec3, Quat)>,
}

impl MannedTurret {
    /// Turns it toward `want` (a world direction) at its speeds for `dt`
    /// seconds, for a gun placed facing `facing` (yaw, radians), and
    /// gives its nodes' matrices as turned.
    pub fn step(&mut self, want: Vec3, facing: f32, dt: f32) -> Vec<Mat4> {
        self.aim = self.aimer.step(
            self.aim,
            &mut self.pitch_rate,
            turret_angles(want, facing),
            dt,
        );
        self.aimer.pose(&self.rest, self.aim.0, self.aim.1)
    }

    /// Its weapon's hardpoint node as the turret stands now (world): the
    /// node at rest, turned and tilted with the turret's bones.
    ///
    /// From the 360 code: a shot starts at the hardpoint node "as it
    /// stands" (`0x8227F698` takes it from the object's posed model via
    /// `0x8241E538`), so a gun that has turned fires from its turned
    /// barrel. PmcCon033's M101A1 (11-27 check of #809): its hardpoint
    /// `b1486ef3` read at rest stayed 4 m north of the gun while she aimed
    /// south-west, and every ray to a target went back through the gun
    /// itself (Entity 1295079, 0.12 m in).
    pub fn hardpoint(&self) -> Option<Vec3> {
        let (i, at, rotation) = self.hardpoint?;
        let rest = self.rest.get(i)?;
        let posed = self.aimer.transform(i, self.aim.0, self.aim.1) * *rest;
        Some(at + rotation * posed.w_axis.truncate())
    }
}

/// `dir`'s yaw from `facing` (across the ground, -pi..pi, toward +x
/// positive as the models' yaw bones turn) and its pitch (up positive).
pub fn turret_angles(dir: Vec3, facing: f32) -> (f32, f32) {
    use std::f32::consts::{PI, TAU};
    let flat = dir.with_y(0.0);
    let yaw = (flat.x.atan2(flat.z) - facing + PI).rem_euclid(TAU) - PI;
    (yaw, dir.y.atan2(flat.length()))
}

/// An emplaced gun's barrel above its place, metres, where its model's
/// hardpoint isn't known (invented: the tripod's gun sits about a
/// crouching soldier's shoulder high).
pub const MANNED_PIVOT: f32 = 1.1;
/// Where an emplaced gun's rounds start, metres along its aim from the
/// pivot: clear of its own emplacement (sandbags, shield, the platform it
/// stands on, a gun beside it). Invented: PmcCon031's grenade launcher
/// burst its rounds on its sandbags 0.9 m out and brought its platform
/// down; its MG beside another put 300 rounds into that one.
pub const MANNED_MUZZLE: f32 = 2.4;

impl Manned {
    /// `dir` held within its turn and tilt.
    pub fn clamp(&self, dir: Vec3) -> Vec3 {
        turret_clamp(dir, self.facing, self.yaw, self.pitch)
    }

    /// Where a round aimed along `aim` (held within its turn) leaves it:
    /// its weapon's `Muzzle` node, the weapon hung from its hardpoint and
    /// turned to `aim` ([`Manned::barrel`]), else [`MANNED_MUZZLE`] out
    /// from the pivot. From samples: the two models' nodes. Inferred:
    /// the weapon turns about its hardpoint, as a vehicle's gun about its
    /// mount.
    ///
    /// From the 360 code: a shot starts at the transform `0x8227F698`
    /// builds for the shot loop (`0x82283A10`): the node named by the
    /// weapon's hardpoint (its word +0x34) on its object's model
    /// (`0x8241E538`), as it stands; only without that node, the object's
    /// own transform (`0x823F8370`). There is no forward offset and no
    /// clearance cast; the round is spawned there (`0x82297C00`, through
    /// the game's spawner `0x82409B38`). So with a hardpoint and no weapon
    /// muzzle node (PmcCon033's M101A1: its hardpoint `b1486ef3` is the
    /// muzzle node of its own model, 4.14 m out and 1.28 m up), the round
    /// starts at the hardpoint itself.
    pub fn muzzle(&self, aim: Vec3) -> Vec3 {
        // The hardpoint as its turret has turned it, where the gun has one.
        let turned = self.turret.as_ref().and_then(MannedTurret::hardpoint);
        match self.barrel {
            Some((mount, muzzle)) => {
                let mount = turned.unwrap_or(mount);
                mount + Quat::from_rotation_arc(Vec3::Z, aim.normalize_or(Vec3::Z)) * muzzle
            }
            None => self.pivot + aim * MANNED_MUZZLE,
        }
    }
}

/// `dir` held within `yaw` (radians either side of `facing`, across the
/// ground) and `pitch` (radians, up positive).
fn turret_clamp(dir: Vec3, facing: f32, yaw: (f32, f32), pitch: (f32, f32)) -> Vec3 {
    use std::f32::consts::{PI, TAU};
    let flat = dir.with_y(0.0);
    let off = (flat.x.atan2(flat.z) - facing + PI).rem_euclid(TAU) - PI;
    let yaw = facing + off.clamp(yaw.0, yaw.1);
    let pitch = dir.y.atan2(flat.length()).clamp(pitch.0, pitch.1);
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    Vec3::new(sy * cp, sp, cy * cp)
}

/// Hurts kept for [`Combat::take_hurts`].
const MAX_HURTS: usize = 16;

/// Rifle shots, rockets, grenades, grenade launcher rounds and an
/// emplaced gun's rounds the player has fired.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fired {
    pub rifle: u32,
    pub rockets: u32,
    pub grenades: u32,
    pub lobbed: u32,
    pub manned: u32,
}

impl Fired {
    /// Every round she has fired, whatever with (the tally counted her
    /// rifle's alone: PmcCon032's 11-27 check fired the grenade launcher
    /// and read 0 rounds to the end).
    pub fn total(&self) -> u32 {
        self.rifle + self.rockets + self.grenades + self.lobbed + self.manned
    }
}

/// What the fighting has come to, for checking the balance against the
/// footage (where her ammunition counter and health box can be read):
/// her rounds at people and what they did, and what was done to her.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    /// Her rounds that struck a living soldier, the damage they did him
    /// (after the damage table), and the soldiers they killed.
    pub hits: u32,
    pub dealt: f32,
    pub kills: u32,
    /// Damage done to her by soldiers' rounds and by blasts, the rounds
    /// that struck her, and the times she went down.
    pub taken_rounds: f32,
    pub taken_blasts: f32,
    pub rounds_on_her: u32,
    pub downs: u32,
}

impl Tally {
    /// The tally in a line: rounds fired is hers to give (the rifle's).
    pub fn line(&self, fired: u32) -> String {
        let per = |n: f32, d: u32| {
            if d == 0 {
                "-".to_owned()
            } else {
                format!("{:.1}", n / d as f32)
            }
        };
        format!(
            "{fired} rounds, {} hits on soldiers ({} a hit), {} killed by rounds ({} rounds, {} hits each); \
             she took {:.0} from {} rounds and {:.0} from blasts, down {} times",
            self.hits,
            per(self.dealt, self.hits),
            self.kills,
            per(fired as f32, self.kills),
            per(self.hits as f32, self.kills),
            self.taken_rounds,
            self.rounds_on_her,
            self.taken_blasts,
            self.downs,
        )
    }
}

impl Default for Combat {
    fn default() -> Self {
        Self {
            hp: 100.0,
            max_hp: 100.0,
            weapon: Weapon::Rifle,
            down: 0.0,
            invincible: false,
            hijack_invincible: false,
            hijack_vehicle: None,
            her_seat_vulnerable: false,
            knocked: None,
            collapses: Vec::new(),
            toss_getup: m2_engine::melee::TOSS_GETUP_SECONDS,
            run_overs: (0, 0.0),
            bumps_her: Vec::new(),
            health_clamp: false,
            sank_dead: false,
            survival: false,
            survival_beat: true,
            coop: false,
            beat: 0.0,
            beat_left: 0.0,
            motion_blur: MOTION_BLUR,
            scripted_health: false,
            revived: false,
            died: false,
            revive_hp: None,
            fanfare_waiting: false,
            pending_hurt: Vec::new(),
            revived_by_scripts: None,
            unkillable_her: false,
            unkillable: std::collections::HashSet::new(),
            fire_lock: false,
            scope_off: false,
            quiet: 0.0,
            heal_wait: 0.0,
            reload: 0.0,
            mg_reload: 0.0,
            manned_run: None,
            bomb_reload: 0.0,
            bombs_dropped: 0,
            manned: None,
            bloom: m2_engine::weapons::Bloom::default(),
            throw_in: None,
            bash_in: None,
            projectiles: Vec::new(),
            tracers: Vec::new(),
            effects: Vec::new(),
            game_fx: Vec::new(),
            feels: std::collections::HashMap::new(),
            shells: std::collections::HashMap::new(),
            sounds: Vec::new(),
            wrecks: Vec::new(),
            part_fx_next: 0.0,
            remarks: Vec::new(),
            health_stage: Default::default(),
            hits: 0,
            knock_rng: m2_game::script_math::EngineRng::default(),
            ignitors: m2_engine::fire::FireAreas::default(),
            fire_by_hash: None,
            blasts: 0,
            blast_effects: std::collections::HashMap::new(),
            death_exit: None,
            death_exit_done: None,
            foliage_blasts: Vec::new(),
            wreck_blasts: std::collections::HashMap::new(),
            part_blasts_fired: Vec::new(),
            wreck_due: None,
            launched: None,
            rider_of: None,
            spare_her: false,
            blast_cone: None,
            muzzle_blasts: Vec::new(),
            last_blast: None,
            last_push: None,
            went_off: Vec::new(),
            went_off_as: Vec::new(),
            explosive_states: Vec::new(),
            struck: Vec::new(),
            picked: Picked::default(),
            second: Some(Weapon::Rpg),
            launcher_rounds: Some(Rounds::of(1 + RPG_SPARE, 1)),
            rifle: Rifle::default(),
            own_rifle: true,
            no_rifle: false,
            scripted_loadout: false,
            hero_damage: HeroDamage::default(),
            rifle_rounds: Rounds::of(RIFLE_CLIP + RIFLE_SPARE, RIFLE_CLIP),
            changing: None,
            grenades: MAX_GRENADES,
            designator: false,
            to_throw: false,
            held_back: None,
            grab_pending: false,
            detonate_pending: false,
            thrown: Vec::new(),
            charge_guids: std::collections::HashMap::new(),
            smoke: None,
            throwing_designator: false,
            held_item: None,
            throw_watch: None,
            ammo_due: false,
            last_launch: None,
            fuses: Vec::new(),
            fires: Vec::new(),
            launcher: Rifle::launcher(Weapon::Rpg),
            carbine: Rifle::default(),
            rpg: Rifle::launcher(Weapon::Rpg),
            gl: Rifle::launcher(Weapon::GrenadeLauncher),
            damage_table: None,
            decals: Default::default(),
            window_decals: Vec::new(),
            debris_crushers: std::collections::HashMap::new(),
            particle_table: None,
            bumping: Default::default(),
            bumping_statics: Default::default(),
            crash_scale: Default::default(),
            turret_motion: Default::default(),
            throwables: Vec::new(),
            explosive: 0,
            charges: 0,
            mines: 0,
            carried: CARRIED,
            charges_thrown: 0,
            scripted_mines: false,
            mine_guids: std::collections::HashMap::new(),
            fire_held: false,
            mount_held: [None; 2],
            into_her_car: 0,
            rider_spots: Vec::new(),
            rider_kills: Vec::new(),
            gunner_kills: Vec::new(),
            lock: None,
            seat: 0,
            vehicle_gun: 0,
            endless_ammo: false,
            ripple: 0,
            mount_launches: 0,
            crews: std::collections::HashMap::new(),
            crew_firing: false,
            crew_homing: None,
            wires: Default::default(),
            warnings: Default::default(),
            scripts: Default::default(),
            warned: None,
            lockers: 0,
            homing_targets: Vec::new(),
            homing_check: false,
            homing_fired: 0,
            homing_bursts: 0,
            gunner_wait: Vec::new(),
            gunner_cycle: Vec::new(),
            gunner_pulled: Vec::new(),
            gunner_clips: Vec::new(),
            gunner_wander: Vec::new(),
            rider_aims: Default::default(),
            pilot_shots: Vec::new(),
            ordered: std::collections::HashMap::new(),
            pilot_view: None,
            pilot_guns: std::collections::HashMap::new(),
            mount_blooms: std::collections::HashMap::new(),
            clock: 0.0,
            log_rounds: false,
            last_stray: (0.0, 0.0),
            pilot_rounds: [0; 2],
            pilot_dry: 0,
            pilot_log: 0.0,
            gunner_rounds: 0,
            seed: 0x2545_f491_4f6c_dd1d,
            fired: Fired::default(),
            ammo_shown: 0,
            counters_shown: 0,
            shots: std::collections::BTreeMap::new(),
            shooters: std::collections::BTreeMap::new(),
            flashes: (0, 0),
            cases: 0,
            impacts: (0, 0),
            table_impacts: 0,
            contacts: Vec::new(),
            crashes: Vec::new(),
            wrecked_now: Vec::new(),
            hit_events: Vec::new(),
            blows: Vec::new(),
            firing: 0,
            vehicle_contacts_heard: 0,
            impact_kinds: std::collections::BTreeMap::new(),
            tally: Tally::default(),
            hurts: Vec::new(),
            hurt_by_her: Default::default(),
            blame: Blame::Hers,
            others_strike: false,
            others_from: 0,
            struck_by_others: Default::default(),
            others_went_off: Vec::new(),
            others_fx: Default::default(),
            others_threw: Default::default(),
            others_mines: Vec::new(),
            on_roof: Default::default(),
            driven: None,
            meetings: Vec::new(),
        }
    }
}

/// The scene's parts a fight touches.
pub struct Field<'a> {
    pub physics: &'a mut Physics,
    pub player: &'a mut Player,
    pub people: &'a mut People,
    pub vehicles: &'a mut [ParkedVehicle],
    pub arsenal: &'a Arsenal,
    pub explosives: &'a mut [Explosive],
}

/// Something placed on the island that blows up when destroyed: what its
/// template leaves on dying (`SpawnOnDeath`) is a blast (`Explosive`).
/// On the island: the fuel tanks, the propane tanks, the docks' pumps, a
/// fuel trailer (77 objects; not the plain barrels, which have neither
/// `Health` nor a blast to leave).
///
/// How it is worn down and goes off is the 360 code's: what hits it takes
/// its `Health` down by the damage times its `ModifierKey` row's cell for
/// the damage's kind (the tanks' row is `Car`: a rifle round a fortieth,
/// a fuel tank's own blast all of it); taken below its `TickDamage`
/// health it burns down by itself ([`BurnDown`]); at none it is destroyed
/// and its blast goes off where it stood, with no delay
/// (`SpawnOnDeath` has none: `SpawnGuid`, `Destroy`, `Align`), wearing
/// down the explosives around it in turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Explosive {
    /// Its index among the island's placed objects ([`SPAWNED`] for one
    /// the scripts made).
    pub object: usize,
    /// The scripts' guid of one they made (`Pg.Spawn`), shown as a prop
    /// keyed by it ([`StaticKey::Entity`]); None for the island's own.
    pub entity: Option<u32>,
    /// Its middle.
    pub at: Vec3,
    /// About how far its sides are from its middle, metres.
    pub size: f32,
    /// Its health left, of its template's `Health`.
    pub hp: f32,
    pub gone: bool,
    /// Its template's `ModifierKey`: its row of the damage table.
    pub row: Option<u32>,
    /// How it burns down once worn low, and seconds into its burning's
    /// current tick once it does.
    pub burn: Option<BurnDown>,
    pub burning: Option<f32>,
    /// The blast it leaves (`SpawnOnDeath`'s `Explosive`).
    pub blast: Option<Blast>,
    /// The health at which its part is damaged (`NodeHealth`'s, 440 of
    /// the fuel tanks' 500; none where it is 0, as it only breaks), and
    /// whether it has come to it.
    pub damaged_at: Option<f32>,
    pub damaged: bool,
    /// Its last hurt was another's strike's ([`Combat::by_another`]).
    pub by_another: bool,
}

impl Explosive {
    /// Whether it has just come to its damaged health (and is not
    /// destroyed): its model's `DamageState` is entered then.
    fn newly_damaged(&mut self) -> bool {
        match self.damaged_at {
            Some(at) if !self.damaged && !self.gone && self.hp <= at => {
                self.damaged = true;
                true
            }
            _ => false,
        }
    }

    /// Takes `hit` off its health: true if that destroyed it. Carried
    /// from above its [`BurnDown`] health to under it, it starts burning
    /// (0x822889F8).
    fn take(&mut self, hit: f32) -> bool {
        if self.gone || hit <= 0.0 {
            return false;
        }
        let before = self.hp;
        self.hp -= hit;
        // Destroyed under a hundredth (0x822889F8's 0.01).
        if self.hp < 0.01 {
            self.gone = true;
            self.burning = None;
            return true;
        }
        if let Some(b) = self.burn
            && before > b.below
            && self.hp < b.below
            && self.burning.is_none()
        {
            self.burning = Some(0.0);
        }
        false
    }

    /// Burns on `dt` seconds: each [`BurnDown::every`] it takes its
    /// `damage` in full (the tick's damage carries no kind; inferred from
    /// 0x8240ADF8's message). True if that destroyed it.
    fn burn_on(&mut self, dt: f32) -> bool {
        let (Some(b), Some(t)) = (self.burn, self.burning.as_mut()) else {
            return false;
        };
        *t += dt;
        let mut ticks = 0;
        while *t >= b.every {
            *t -= b.every;
            ticks += 1;
        }
        (0..ticks).any(|_| self.take(b.damage))
    }
}

/// Explosives whose template's name holds this are the bases' great fuel
/// tanks, this far from their middles to their sides (metres; a guess
/// from how they look, as is [`EXPLOSIVE_SIZE`]).
const FUEL_TANKS: (&str, f32) = ("fueltanks", 5.0);
/// How far the other explosives' sides are from their middles, metres.
const EXPLOSIVE_SIZE: f32 = 1.0;
/// How far past its size a round can land and still hit it, metres.
const HIT_SLACK: f32 = 0.5;

/// The blast template `t`'s objects leave on dying: the first of its
/// `SpawnOnDeath`s that is an `Explosive`.
pub fn left_blast(db: &m2_engine::Templates, t: u32) -> Option<Blast> {
    let (spawn, e) = db
        .leavings
        .spawns
        .get(&t)?
        .iter()
        .find_map(|s| db.explosions.get(s).map(|e| (*s, e)))?;
    Some(Blast {
        template: spawn,
        radius: e.radius,
        damage: e.damage,
        min_damage: e.least,
        max_force: e.force,
        key: (e.kind != 0).then_some(e.kind),
        detail: 0,
        arc: 0.0,
        parts: None,
    })
}

/// The island's explosives: its placed objects whose templates leave a
/// blast on dying and have a `Health` that something can wear down.
pub fn explosives(index: &m2_engine::WorldIndex) -> Vec<Explosive> {
    let db = &index.template_db;
    index
        .objects
        .iter()
        .enumerate()
        .filter_map(|(object, o)| explosive(db, o.template, o.position, object, None))
        .collect()
}

/// [`Explosive::object`] of one the scripts made.
pub const SPAWNED: usize = usize::MAX;

/// An object of template `t` standing at `position` as an explosive, if
/// its template leaves a blast on dying and has a `Health` something can
/// wear down: island object `object`, or the scripts' `entity`.
pub fn explosive(
    db: &m2_engine::Templates,
    t: u32,
    position: Vec3,
    object: usize,
    entity: Option<u32>,
) -> Option<Explosive> {
    let durability = db
        .durability
        .get(&t)
        .filter(|d| !d.invincible && d.health > 0.0)?;
    let blast = left_blast(db, t)?;
    let size = db
        .names
        .get(&t)
        .filter(|n| n.to_ascii_lowercase().contains(FUEL_TANKS.0))
        .map_or(EXPLOSIVE_SIZE, |_| FUEL_TANKS.1);
    Some(Explosive {
        object,
        entity,
        at: position + Vec3::Y * size.min(1.2),
        size,
        hp: durability.health,
        gone: false,
        row: db.modifiers.get(&t).copied(),
        burn: durability.burn,
        burning: None,
        blast: Some(blast),
        damaged_at: db
            .part_healths
            .get(&t)
            .and_then(|p| p.parts.first())
            .map(|p| p.damaged_at)
            .filter(|&h| h > 0.0),
        damaged: false,
        by_another: false,
    })
}

impl Combat {
    /// What the fight holds and queues, for the memory log
    /// ([`crate::mem_log`]).
    pub fn memory(&self) -> Vec<m2_engine::memory::Held> {
        use m2_engine::memory::{Held, vec};
        let shots = self.projectiles.len() + self.tracers.len() + self.effects.len();
        let shot_bytes = vec(&self.projectiles) + vec(&self.tracers) + vec(&self.effects);
        let decals = [&self.decals.small, &self.decals.large];
        let own = |d: &m2_engine::decals::Decal| vec(&d.vertices);
        let cut = |list: &&Vec<_>| vec(list) + list.iter().map(own).sum::<u64>();
        // Lists some other part of the game is to empty.
        let queued = [
            (self.game_fx.len(), vec(&self.game_fx)),
            (self.sounds.len(), vec(&self.sounds)),
            (self.wrecks.len(), vec(&self.wrecks)),
            (self.remarks.len(), vec(&self.remarks)),
            (self.collapses.len(), vec(&self.collapses)),
            (self.foliage_blasts.len(), vec(&self.foliage_blasts)),
            (self.part_blasts_fired.len(), vec(&self.part_blasts_fired)),
            (self.muzzle_blasts.len(), vec(&self.muzzle_blasts)),
            (self.explosive_states.len(), vec(&self.explosive_states)),
            (self.struck.len(), vec(&self.struck)),
        ];
        vec![
            Held::new("shots and effects", shots, shot_bytes),
            Held::new(
                "decals",
                decals.iter().map(|d| d.len()).sum(),
                decals.iter().map(cut).sum(),
            ),
            Held::new(
                "queues",
                queued.iter().map(|q| q.0).sum(),
                queued.iter().map(|q| q.1).sum(),
            ),
        ]
    }

    /// Drops every round, rocket and grenade in flight, as a load does
    /// (from the 360 code: the reset 0x8230C740 sends the round pool's
    /// list, `World_ClearRemovalList` 0x822975E0, to removal): how many.
    pub fn drop_rounds(&mut self) -> usize {
        let n = self.projectiles.len();
        self.projectiles.clear();
        self.tracers.clear();
        n
    }

    /// The sound set of the weapon in her hands (its template's
    /// `SoundEffect`), if it has one: what her clips' `sound_weapon`
    /// events ask the `Sounds` table with ([`crate::scene::cue_param`]).
    pub fn held_sound_set(&self) -> Option<u32> {
        match self.weapon {
            Weapon::Rifle => self.rifle.feel.sound_set,
            _ => self.launcher.feel.sound_set,
        }
    }

    /// The sound set of gun template `template` (its `SoundEffect`), if
    /// read: a soldier's gun, for his clips' `sound_weapon` events.
    pub fn gun_sound_set(&self, template: u32) -> Option<u32> {
        self.feels.get(&template).and_then(|f| f.sound_set)
    }

    /// The `WeaponHint`s of the guns she carries: her rifle's, and the
    /// launcher's while she has one. Soldiers rate her threat by every
    /// weapon in her inventory, carried or in her hands (0x822EC1B8 walks
    /// the holder's items), not only the one she holds.
    pub fn carried_hints(&self) -> [Option<m2_engine::weapons::FireHint>; 2] {
        [self.rifle.hint, self.second.and(self.launcher.hint)]
    }

    /// Rockets, grenades and rounds in flight: what, where, velocity.
    pub fn projectiles(&self) -> impl Iterator<Item = (Flying, Vec3, Vec3)> + '_ {
        let tracers = self
            .tracers
            .iter()
            .map(|t| (Flying::Shot(t.model), t.at, t.dir * t.speed));
        let flying = self.projectiles.iter().filter_map(|p| match *p {
            Projectile::Rocket {
                shell: true,
                at,
                velocity,
                model,
                ..
            } => Some((Flying::Shot(model?), at, velocity)),
            Projectile::Bullet {
                at, velocity, shot, ..
            } => Some((Flying::Shot(shot.ammo?.model?), at, velocity)),
            Projectile::Army {
                at,
                velocity,
                round,
                ..
            } => Some((Flying::Shot(round.gun?.round_model?), at, velocity)),
            Projectile::Rocket {
                at, velocity, look, ..
            } => Some((Flying::Rocket(look.and_then(|l| l.model)), at, velocity)),
            Projectile::Grenade { at, velocity, .. } => Some((Flying::Grenade, at, velocity)),
            Projectile::Round {
                at, velocity, look, ..
            } => Some((Flying::Round(look.and_then(|l| l.model)), at, velocity)),
            Projectile::Charge {
                at,
                velocity,
                model,
                ..
            } => Some((Flying::Charge(model), at, velocity)),
        });
        flying.chain(tracers)
    }

    /// Flies the rounds drawn on their way ([`Tracer`]) for `dt` seconds.
    pub fn fly_tracers(&mut self, dt: f32) {
        self.tracers.retain_mut(|t| {
            t.at += t.dir * (t.speed * dt);
            t.left -= t.speed * dt;
            t.left > 0.0
        });
    }

    /// Shows a round of `ammo` on its way from `from` to `to`
    /// ([`Tracer`]), `hers` or another's
    /// ([`m2_engine::weapons::launch_speed`]).
    pub fn round_seen(
        &mut self,
        ammo: &m2_engine::weapons::Ammo,
        (from, to): (Vec3, Vec3),
        hers: bool,
    ) {
        let Some(model) = ammo.model else { return };
        let way = to - from;
        self.tracers.push(Tracer {
            at: from,
            dir: way.normalize_or(Vec3::Z),
            speed: m2_engine::weapons::launch_speed(ammo.velocity, ammo.human_boost, hers).max(1.0),
            left: way.length(),
            model,
        });
    }

    /// Her C4 out in the world (thrown, not yet gone off): its number,
    /// its ammunition's template (`C4 Projectile`) and where it is. Each
    /// is an object of the scripts' world while it lies (its template's
    /// script, `C4`, blinks and beeps it).
    pub fn charges_lying(&self) -> impl Iterator<Item = (u32, u32, Vec3)> + '_ {
        self.projectiles.iter().filter_map(|p| match *p {
            Projectile::Charge {
                id,
                ammo,
                at,
                mine: None,
                ..
            } => Some((id, ammo, at)),
            _ => None,
        })
    }

    /// Her mines lying armed: number, the template each has become
    /// (`Proximity Mine (Planted)`) and where it lies.
    pub fn mines_planted(&self) -> impl Iterator<Item = (u32, u32, Vec3)> + '_ {
        self.projectiles.iter().filter_map(|p| match *p {
            Projectile::Charge {
                id,
                at,
                timer,
                mine: Some(m),
                ..
            } if timer <= 0.0 => Some((id, m.planted, at)),
            _ => None,
        })
    }

    /// Takes charge or mine `id` away (its script removed it: a mine that
    /// popped up).
    pub fn remove_charge(&mut self, id: u32) {
        self.projectiles
            .retain(|p| !matches!(*p, Projectile::Charge { id: i, .. } if i == id));
    }

    /// Takes up `weapon` (a launcher: the RPG or a grenade launcher) in
    /// the launcher's place, `rounds` with it, and has it up: what she
    /// carried there, if anything, she leaves, with its rounds (the
    /// RPG's are endless: none).
    pub fn equip(&mut self, weapon: Weapon, rounds: u32) -> Option<(Weapon, u32)> {
        let gun = match weapon {
            Weapon::GrenadeLauncher => self.gl.clone(),
            Weapon::Rpg => self.rpg.clone(),
            Weapon::Rifle => self.carbine.clone(),
        };
        self.equip_gun(gun, rounds).map(|(g, n)| (g.slot(), n))
    }

    /// Takes up gun `gun` with `rounds` (none: full, a clip and its spare
    /// clips): a gun that fires rounds in her rifle's place, a launcher in
    /// the launcher's. What she carried there she leaves, with its rounds.
    pub fn equip_gun(&mut self, gun: Rifle, rounds: u32) -> Option<(Rifle, u32)> {
        let slot = gun.slot();
        let clip = gun.clip.max(1);
        let rounds = if rounds == 0 {
            clip + gun.spare
        } else {
            rounds
        };
        self.weapon = slot;
        if slot == Weapon::Rifle {
            let kept = self.rifle_rounds.total();
            let old = std::mem::replace(&mut self.rifle, gun);
            self.rifle_rounds = Rounds::of(rounds.min(clip + self.rifle.spare), clip);
            self.own_rifle = false;
            self.no_rifle = false;
            self.changing = None;
            return Some((old, kept));
        }
        let kept = self.launcher_rounds.take().map_or(0, Rounds::total);
        let old = std::mem::replace(&mut self.launcher, gun);
        let left = self.second.map(|_| (old, kept));
        self.launcher_rounds = Some(Rounds::of(rounds, clip));
        self.second = Some(slot);
        self.lock = None;
        left
    }

    /// Gun `spec` as she takes it up: the carbine, RPG or grenade
    /// launcher she knows, else as its template says.
    pub fn stock(&self, spec: &WeaponSpec) -> Rifle {
        [&self.carbine, &self.rpg, &self.gl]
            .into_iter()
            .find(|g| g.template == Some(spec.template))
            .cloned()
            .unwrap_or_else(|| Rifle::from_spec(spec))
    }

    /// Hands her the game's weapons as their templates say (`arms`), and
    /// the damage table: the carbine, the RPG and the grenade launcher by
    /// name, and the grenade, C4 and proximity mine to throw.
    pub fn arm(&mut self, arms: &m2_engine::weapons::Arms, table: Option<DamageTable>) {
        self.damage_table = table;
        self.homing_targets = arms.homing_targets.clone();
        self.feels = arms.weapons.iter().map(|(&id, w)| (id, w.feel)).collect();
        self.shells = arms.weapons.iter().map(|(&id, w)| (id, w.ammo)).collect();
        if let Some(c) = arms.named("Carbine") {
            self.carbine = Rifle::from_spec(c);
            if !self.own_rifle {
                self.rifle = self.carbine.clone();
            }
        }
        if let Some(r) = arms.named("RPG") {
            self.rpg = Rifle::from_spec(r);
        }
        if let Some(g) = arms.named("Grenade Launcher") {
            // Its `MaxAmmoReserve` is 0; the footage's HUD shows the
            // crate's 3 clips as 6 loaded and 2 more, so 2 spare clips.
            let gl = Rifle::from_spec(g);
            self.gl = Rifle {
                spare: if gl.spare == 0 {
                    LAUNCHER_SPARE
                } else {
                    gl.spare
                },
                ..gl
            };
        }
        if self.second.is_some() {
            self.launcher = match self.launcher.slot() {
                Weapon::GrenadeLauncher => self.gl.clone(),
                _ => self.rpg.clone(),
            };
            let clip = self.launcher.clip.max(1);
            self.launcher_rounds = Some(Rounds::of(clip + self.launcher.spare, clip));
        }
        if let Some(g) = arms.thrown("Grenade") {
            self.set_thrown(
                g.clone(),
                arms.thrown("C4").cloned(),
                arms.thrown("Proximity Mine").cloned(),
            );
        }
    }

    /// Lands her with the carbine alone, as the first contract starts:
    /// its scripts give her a carbine, grenades and C4 afresh and fill
    /// only the carbine, so she has no grenades (none in the footage until
    /// a pickup).
    pub fn carbine_only(&mut self) {
        self.rifle = self.carbine.clone();
        self.own_rifle = false;
        self.no_rifle = false;
        self.rifle_rounds = Rounds::of(RIFLE_CLIP, RIFLE_CLIP);
        self.changing = None;
        self.second = None;
        self.launcher_rounds = None;
        self.grenades = 0;
        self.charges = 0;
        self.mines = 0;
        self.carried = CARRIED;
        self.explosive = 0;
        self.weapon = Weapon::Rifle;
    }

    /// Hands her `rifle` in the rifle's place as the contract's scripts
    /// give it (PmcCon001's `Assault Rifle`): one clip in, nothing in
    /// reserve until the scripts give her some, and nothing else.
    pub fn scripted_rifle(&mut self, rifle: Rifle) {
        self.carbine_only();
        self.rifle_rounds = Rounds::of(rifle.clip, rifle.clip);
        self.rifle = rifle;
    }

    /// Hands her `gun` as the contract's scripts give it, by what it
    /// fires: a gun that fires rounds in the rifle's place
    /// ([`scripted_rifle`](Self::scripted_rifle)); a launcher (PmcCon032's
    /// `Grenade Launcher`) in the launcher's, up, one clip in and nothing
    /// in reserve, the rifle's place left empty, as she was handed nothing
    /// else.
    ///
    /// From samples: what a weapon fires is its ammunition's template
    /// (the grenade launcher's `GL Projectile`, a lobbed round that bursts),
    /// whatever the scripts' list puts it first; in the rifle's place it
    /// fired hit-scan rounds with no burst, and the statues never broke
    /// (nightly 2026-11-26). Which of her places the 360 shows it in is
    /// the port's model ([`Rifle::slot`]).
    pub fn scripted_gun(&mut self, gun: Rifle) {
        if gun.slot() == Weapon::Rifle {
            self.scripted_rifle(gun);
            return;
        }
        self.carbine_only();
        self.rifle_rounds = Rounds::default();
        self.no_rifle = true;
        let clip = gun.clip.max(1);
        self.equip_gun(gun, clip);
    }

    /// Hands her `gun` beside the first of the scripts' loadout, on her
    /// back: one clip in, nothing in reserve. Whether there was room.
    ///
    /// Recovered (0x824A0C38): a loadout gives up to two primaries, the
    /// first in use and the second stowed. Here the two must be a gun and
    /// a launcher, as the port has one place for each ([`Rifle::slot`],
    /// Invented); a second of the same kind is left out.
    pub fn stowed_gun(&mut self, gun: Rifle) -> bool {
        let room = match gun.slot() {
            Weapon::Rifle => self.no_rifle,
            _ => self.second.is_none(),
        };
        if room {
            let in_hand = self.weapon;
            let clip = gun.clip.max(1);
            self.equip_gun(gun, clip);
            self.weapon = in_hand;
        }
        room
    }

    /// The scripts hand her the weapons `names` in place of hers, each
    /// with nothing in reserve: the first gun named in her hand (the first
    /// contract's `Carbine`, PmcCon001's `Assault Rifle`), as its template
    /// in `arms` says, a second on her back; with none named, the carbine.
    pub fn scripted_weapons(&mut self, arms: Option<&m2_engine::weapons::Arms>, names: &[String]) {
        let guns: Vec<Rifle> = names
            .iter()
            .filter_map(|name| {
                if let Some(spec) = arms.and_then(|a| a.named(name)) {
                    return Some(self.stock(spec));
                }
                [&self.carbine, &self.rpg, &self.gl]
                    .into_iter()
                    .find(|g| g.name.eq_ignore_ascii_case(name))
                    .cloned()
            })
            .take(2)
            .collect();
        let mut guns = guns.into_iter();
        match guns.next() {
            Some(gun) => {
                eprintln!("mission: her gun is the {} ({} a clip)", gun.name, gun.clip);
                self.scripted_gun(gun);
            }
            None => self.carbine_only(),
        }
        for gun in guns {
            let name = gun.name.clone();
            let room = self.stowed_gun(gun);
            eprintln!(
                "mission: her other gun is the {name}{}",
                if room { "" } else { ": no place for it" }
            );
        }
        self.carry_thrown(names.iter().map(String::as_str));
    }

    /// What she carries, as the scripts list it: each weapon's template
    /// name and its spare clips (what she has to throw: how many). The
    /// guns first, the one in hand before the other, then what she
    /// throws, the chosen one first (Recovered: 0x82325EA0).
    ///
    /// The 360 counts whole spare clips and a reload uses one up
    /// (0x82285118); here a clip's unspent rounds go back to the spare
    /// ones, so a part of a clip isn't counted (Invented).
    pub fn held_weapons(&self) -> Vec<(String, u32)> {
        let clips = |g: &Rifle, r: Rounds| (g.name.clone(), r.stored / g.clip.max(1));
        let mut held = Vec::new();
        if !self.no_rifle {
            held.push(clips(&self.rifle, self.rifle_rounds));
        }
        if self.second.is_some() {
            held.push(clips(
                &self.launcher,
                self.launcher_rounds.unwrap_or_default(),
            ));
            if self.weapon != Weapon::Rifle {
                held.rotate_right(1);
            }
        }
        let n = self.throwables.len();
        for i in (0..n).map(|k| (self.explosive + k) % n) {
            if let Some(t) = self.throwables[i]
                .as_ref()
                .filter(|_| self.carries_thrown(i))
            {
                held.push((t.name.clone(), self.explosives(i)));
            }
        }
        held
    }

    /// Has her carry her own rifle `rifle` (free roam), full: a clip in
    /// and its template's spare clips.
    pub fn take_own_rifle(&mut self, rifle: Rifle) {
        self.rifle_rounds = Rounds::of(rifle.clip + rifle.spare, rifle.clip);
        self.rifle = rifle;
        self.own_rifle = true;
        self.no_rifle = false;
        self.changing = None;
    }

    /// Rounds taken from a pickup for `weapon`: the grenade launcher's go
    /// with the one she carries (none, they are lost), the rifle's to its
    /// spare clips; the RPG's only add to what the HUD counts.
    pub fn take_ammo(&mut self, weapon: Weapon, rounds: u32) {
        match (weapon, &mut self.launcher_rounds) {
            (Weapon::Rifle, _) => {
                let r = &mut self.rifle_rounds;
                r.stored = (r.stored + rounds).min(self.rifle.spare);
            }
            (w, Some(r)) if self.second == Some(w) => {
                r.stored = (r.stored + rounds).min(self.launcher.spare)
            }
            (Weapon::GrenadeLauncher, _) => {}
            _ => self.picked.add(weapon, rounds),
        }
    }

    /// Her health as the health box shows it: of 100.
    /// Her drawn weapon's spread as `GuiReticleUpdate` passes it: from the
    /// 360 code (0x8234E060), the larger of the weapon's cone (its record's
    /// +0x10, degrees) and its spread now (0x82282F98), in radians, times
    /// 1.8. The rifle's cone as it stands ([`m2_engine::weapons::Feel::cone`]);
    /// the launcher's at rest. The record's +0x10 taken as `ScatterMin`
    /// (inferred), which the cone never falls below. At an emplaced gun,
    /// that gun's: in a seat its weapon is the drawn one (0x8228EAE8).
    pub fn reticle_spread(&self) -> Option<f32> {
        if let Some(m) = &self.manned {
            let feel = &m.weapon.feel;
            let cone = feel.cone(0.0).max(feel.scatter_min());
            return Some(cone.to_radians() * RETICLE_SPREAD);
        }
        let cone = match self.weapon {
            Weapon::Rifle => {
                let feel = &self.rifle.feel;
                feel.cone(self.bloom.added).max(feel.scatter_min())
            }
            Weapon::Rpg | Weapon::GrenadeLauncher => {
                let feel = &self.launcher.feel;
                feel.cone(0.0).max(feel.scatter_min())
            }
        };
        Some(cone.to_radians() * RETICLE_SPREAD)
    }

    pub fn hp_percent(&self) -> f32 {
        self.hp * 100.0 / self.max_hp.max(1.0)
    }

    /// What an ammunition pickup's `Pickup` records (each its ammunition
    /// template and amount) give her: each record goes to the first of her
    /// rifle, the gun in the launcher's place and the thrown weapons she
    /// carries ([`carries_thrown`](Self::carries_thrown)) that `takes` it
    /// (asked with the weapon's template, the ammunition it fires and the
    /// record's). A gun's amount counts its clips (the crate launcher's 3
    /// are the footage's "6 2"); a thrown weapon's counts itself.
    ///
    /// From the 360 code (0x8228F5E8 -> 0x82285C98): a record goes to a
    /// weapon she carries that fires it, whatever that weapon has left, so
    /// her C4 takes a charge with none in reserve.
    pub fn refill(
        &self,
        records: &[(u32, u32)],
        takes: impl Fn(Option<u32>, Option<u32>, u32) -> bool,
    ) -> Refill {
        let gun = |g: &Rifle, ammo| takes(g.template, g.ammo.map(|a| a.template), ammo);
        let mut out = Refill::default();
        for &(ammo, n) in records {
            if gun(&self.rifle, ammo) {
                out.rifle += n * self.rifle.clip.max(1);
            } else if self.second.is_some() && gun(&self.launcher, ammo) {
                out.launcher += n * self.launcher.clip.max(1);
            } else if let Some(i) = self.thrown_taking(ammo, &takes) {
                *out.explosives_mut(i) += n;
            }
        }
        out
    }

    /// The first of the thrown weapons she carries that `takes` the
    /// ammunition `ammo` ([`refill`](Self::refill)).
    fn thrown_taking(
        &self,
        ammo: u32,
        takes: &impl Fn(Option<u32>, Option<u32>, u32) -> bool,
    ) -> Option<usize> {
        self.throwables.iter().enumerate().position(|(i, t)| {
            self.carries_thrown(i)
                && t.as_ref()
                    .is_some_and(|t| takes(Some(t.template), Some(t.ammo.template), ammo))
        })
    }

    /// What a pickup gives her ([`refill`](Self::refill)), and its health:
    /// as much as she has room for, health up to full.
    pub fn take_supplies(&mut self, refill: Refill, health: f32) {
        if refill.rifle > 0 {
            self.take_ammo(Weapon::Rifle, refill.rifle);
        }
        if let Some(w) = self.second.filter(|_| refill.launcher > 0) {
            self.take_ammo(w, refill.launcher);
        }
        for i in 0..3 {
            // Over its most already (the scripts' endless reserve), it
            // keeps what it has.
            let most = self.most_explosives(i);
            let n = self.explosives_mut(i);
            *n = n.saturating_add(refill.explosives(i)).min(most).max(*n);
        }
        self.hp = (self.hp + health).min(self.max_hp);
    }

    /// Whether ammunition or health lying there gives her anything she
    /// has room for: what she walks over she takes only then.
    pub fn can_use(&self, refill: Refill, health: f32) -> bool {
        let rifle = refill.rifle > 0 && self.rifle_rounds.stored < self.rifle.spare;
        let launcher = refill.launcher > 0
            && self.second.is_some()
            && self
                .launcher_rounds
                .is_some_and(|r| r.stored < self.launcher.spare);
        rifle
            || launcher
            || (0..3)
                .any(|i| refill.explosives(i) > 0 && self.explosives(i) < self.most_explosives(i))
            || (health > 0.0 && self.hp < self.max_hp)
    }

    /// Why walking over a pickup whose `records` (ammunition template,
    /// amount) and `health` give her nothing she has room for leaves it
    /// lying, for the log: each record a weapon of hers takes (as
    /// [`refill`](Self::refill) asks `takes`) with that weapon's rounds and
    /// room, the records that give none (an amount of 0: the `Ammo Pickup
    /// (1xC4)`'s grenades), how many none of hers takes and what hers fire,
    /// and her health against the most. `name` names a template.
    pub fn refusal(
        &self,
        records: &[(u32, u32)],
        health: f32,
        takes: impl Fn(Option<u32>, Option<u32>, u32) -> bool,
        name: impl Fn(u32) -> String,
    ) -> String {
        let gun = |g: &Rifle, ammo| takes(g.template, g.ammo.map(|a| a.template), ammo);
        let mut why = Vec::new();
        let mut none = 0;
        for &(ammo, n) in records {
            if n == 0 {
                why.push(format!("its {} record gives none", name(ammo)));
            } else if gun(&self.rifle, ammo) {
                let r = self.rifle_rounds;
                why.push(format!(
                    "{} {n} to her {}, full at {}+{} of {} spare",
                    name(ammo),
                    self.rifle.name,
                    r.clip,
                    r.stored,
                    self.rifle.spare
                ));
            } else if self.second.is_some() && gun(&self.launcher, ammo) {
                let r = self.launcher_rounds.unwrap_or_default();
                why.push(format!(
                    "{} {n} to her {}, full at {}+{} of {} spare",
                    name(ammo),
                    self.launcher.name,
                    r.clip,
                    r.stored,
                    self.launcher.spare
                ));
            } else if let Some(i) = self.thrown_taking(ammo, &takes) {
                why.push(format!(
                    "{} {n} to her {}, at {} of {}",
                    name(ammo),
                    self.throwables[i].as_ref().map_or("?", |t| &t.name),
                    self.explosives(i),
                    self.most_explosives(i)
                ));
            } else {
                none += 1;
            }
        }
        if none > 0 {
            let fires = |g: &Rifle| g.ammo.map_or_else(|| "?".to_owned(), |a| name(a.template));
            let thrown: Vec<String> = (0..self.throwables.len())
                .filter(|&i| self.carries_thrown(i))
                .filter_map(|i| self.throwables[i].as_ref())
                .map(|t| format!(", her {} is {}", t.name, name(t.ammo.template)))
                .collect();
            why.push(format!(
                "{none} of {} records for no weapon of hers (her {} fires {}{}{})",
                records.len(),
                self.rifle.name,
                fires(&self.rifle),
                match self.second {
                    Some(_) => format!(
                        ", her {} fires {}",
                        self.launcher.name,
                        fires(&self.launcher)
                    ),
                    None => String::new(),
                },
                if thrown.is_empty() {
                    ", nothing to throw".to_owned()
                } else {
                    thrown.concat()
                }
            ));
        }
        if health > 0.0 {
            why.push(format!(
                "{health} health, she has {:.0} of {:.0}",
                self.hp, self.max_hp
            ));
        }
        if why.is_empty() {
            "it gives nothing walked over".to_owned()
        } else {
            why.join("; ")
        }
    }

    /// The weapons she carries but doesn't hold, which hang on her back:
    /// the rifle on her right unless it is up in her hands, and what she
    /// carries in the launcher's place on her left unless that is (with
    /// `in_hand` false, her hands hold something else: a grenade, the
    /// designator); the one alone on her right, a little right of her
    /// spine, as the PC video's hangs (round 98).
    pub fn slung(&self, in_hand: bool) -> [Option<Weapon>; 2] {
        let up = |w: Weapon| in_hand && self.weapon == w;
        match [
            Some(Weapon::Rifle).filter(|&w| !up(w)),
            self.second.filter(|&w| !up(w)),
        ] {
            [None, alone] => [alone, None],
            both => both,
        }
    }

    /// The weapon up in her hands as her clips see it: its carry class
    /// and the side of her back it hangs on (the rifle's right, the
    /// launcher's left; [`slung`](Self::slung)).
    pub fn in_hand(&self) -> crate::held::InHand {
        use crate::held::{InHand, Side};
        use m2_assets::animation_table::RIFLE;
        match self.weapon {
            Weapon::Rifle => InHand {
                class: self.rifle.class.unwrap_or(RIFLE),
                side: Side::Right,
            },
            _ => InHand {
                class: self
                    .launcher
                    .class
                    .unwrap_or_else(|| m2_assets::name_hash("rocket")),
                side: Side::Left,
            },
        }
    }

    /// Cues `s` to be heard with the fight's sounds.
    pub fn cue_sound(&mut self, s: Sound) {
        self.sounds.push(s);
    }

    /// How the weapon up in her hands sets her camera
    /// (`HumanCameraModifier`), if its template says.
    pub fn camera_feel(&self) -> Option<m2_engine::weapons::CameraFeel> {
        match self.weapon {
            Weapon::Rifle => self.rifle.camera,
            _ => self.launcher.camera,
        }
    }

    /// The scope of the weapon up in her hands, if it has one: its zoom.
    /// Whether her clip is being changed (a reload under way).
    pub fn reloading(&self) -> bool {
        self.changing.is_some()
    }

    pub fn scope(&self) -> Option<m2_engine::binocular_camera::ZoomParams> {
        if self.scope_off {
            return None;
        }
        match self.weapon {
            Weapon::Rifle => self.rifle.scope,
            _ => self.launcher.scope,
        }
    }

    /// Whether the weapon in the launcher's place can fire: the RPG
    /// always, a grenade launcher with rounds left.
    pub fn second_loaded(&self) -> bool {
        match self.second {
            Some(Weapon::GrenadeLauncher) => self.launcher_rounds.is_some_and(|r| r.total() > 0),
            Some(_) => true,
            None => false,
        }
    }

    /// Tank shells in flight.
    pub fn shells(&self) -> usize {
        self.projectiles
            .iter()
            .filter(|p| matches!(p, Projectile::Rocket { shell: true, .. }))
            .count()
    }

    /// Where blasts went off since sounds were last taken.
    pub fn explosions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.sounds.iter().filter_map(|s| match s {
            Sound::Explosion { at, .. } => Some(*at),
            _ => None,
        })
    }

    /// A blast at `at`, as heard.
    #[cfg(test)]
    pub fn blast_for_test(&mut self, at: Vec3) {
        self.sounds.push(Sound::Explosion { at, of: None });
    }

    pub fn take_sounds(&mut self) -> Vec<Sound> {
        std::mem::take(&mut self.sounds)
    }

    /// Hurts her as a hit from `from` does, without the hit (for
    /// screenshots of the HUD's hit arcs). Leaves her on her feet.
    pub fn hurt_from(&mut self, damage: f32, from: Vec3) {
        if self.hurts.len() >= MAX_HURTS {
            self.hurts.remove(0);
        }
        self.hurts.push((damage, Some(from)));
        self.hp = (self.hp - damage).max(1.0);
    }

    /// Hurts since the last call: damage and where from.
    pub fn take_hurts(&mut self) -> Vec<(f32, Option<Vec3>)> {
        std::mem::take(&mut self.hurts)
    }

    pub fn take_remarks(&mut self) -> Vec<Remark> {
        std::mem::take(&mut self.remarks)
    }

    /// The fires the effects `asked` bring into being: each template they
    /// set off, and what its links set off in turn, that has an `Ignitor`
    /// (`RuntimeIgnitor_Create` 0x82404728, as the object spawns), at its
    /// place, riding on the vehicle the effect rides on, held while a held
    /// effect's source keeps calling.
    pub fn start_fires(&mut self, asked: &[GameFx], t: &m2_engine::world::Templates) {
        if t.fires.is_empty() {
            return;
        }
        let others = std::mem::take(&mut self.others_fx);
        for (k, fx) in asked.iter().enumerate() {
            let id = match &fx.template {
                FxTemplate::Id(id) => Some(*id),
                FxTemplate::Name(n) => t.id(n),
                FxTemplate::Hash(h) => self
                    .fire_by_hash
                    .get_or_insert_with(|| {
                        let mut ids: Vec<(&u32, &String)> = t.names.iter().collect();
                        // Of twins by name, the lowest id's.
                        ids.sort_unstable_by_key(|&(&id, _)| std::cmp::Reverse(id));
                        ids.into_iter()
                            .map(|(&id, n)| (m2_assets::name_hash(n), id))
                            .collect()
                    })
                    .get(h)
                    .copied(),
            };
            let Some(id) = id else { continue };
            for (child, offset, _) in crate::particles::link_tree(id, &t.links) {
                let Some(fire) = t.fires.get(&child) else {
                    continue;
                };
                let offset = fx.turn.map_or(offset, |q| q * offset);
                // Riding on a vehicle; on anything else, where it was put.
                let owner = fx
                    .owner
                    .filter(|(k, _, _)| k >> 40 == 1)
                    .map(|(k, at, turn)| (k, at + turn * offset));
                let hold = fx.hold.map(|k| k ^ u64::from(child));
                let rand = self.random() + 0.5;
                let area = self
                    .ignitors
                    .start(child, fire, fx.at + offset, owner, hold, rand);
                area.others = others.contains(&k);
                // A script stops it by what it was started on and as.
                if let (Some((on, _, _)), FxTemplate::Hash(h)) = (fx.owner, &fx.template) {
                    area.from = Some((on, *h));
                }
            }
        }
    }

    /// The fires burn what is about them (`RuntimeIgnitor_Step`
    /// 0x8220D160, [`m2_engine::fire`]): her on foot, people and vehicles,
    /// each scaled by the damage table's `Fire` cell for it (her `Hero`
    /// row, a person's `ModifierKey` row, a vehicle's). A person's body is
    /// taken as the line from feet to head, a vehicle's as its box
    /// (inferred: the bodies' shapes are the port's). Props and buildings
    /// don't burn yet.
    fn burn(&mut self, f: &mut Field<'_>, dt: f32) {
        use m2_engine::fire::{Body, FIRE_KEY, burnt};
        {
            let physics: &Physics = f.physics;
            let vehicles: &[ParkedVehicle] = f.vehicles;
            self.ignitors.step(dt, &|owner| {
                let i = usize::try_from(owner ^ (1 << 40)).ok()?;
                let body = vehicles
                    .get(i)?
                    .id
                    .and_then(|id| physics.vehicle_transform(id))?;
                let (_, turn, at) = body.to_scale_rotation_translation();
                Some((at, turn))
            });
        }
        if self.ignitors.areas.is_empty() || dt <= 0.0 {
            return;
        }
        #[derive(Clone, Copy, PartialEq)]
        enum Who {
            Her,
            Person(usize),
            Vehicle(usize),
        }
        let along = |a: Vec3, b: Vec3, p: Vec3| {
            let ab = b - a;
            let s = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
            a + ab * s
        };
        let mut hurts: Vec<(Who, f32, Vec3, bool)> = Vec::new();
        let mut first: Vec<(usize, bool)> = Vec::new();
        {
            let physics: &Physics = f.physics;
            let vehicles: &[ParkedVehicle] = f.vehicles;
            let table = self.damage_table.as_ref();
            let hers = table.map_or(1.0, |t| t.cell(m2_assets::name_hash("Hero"), FIRE_KEY));
            let seen = |c: Vec3| {
                let eye = self
                    .pilot_view
                    .map_or(f.player.character.position, |(eye, _)| eye);
                eye.distance(c) < m2_engine::chatter_lines::FIRE_SEEN
                    && crate::npc::in_view(self.pilot_view, c)
            };
            for (i, area) in self.ignitors.areas.iter().enumerate() {
                let c = area.at;
                // Another's strike lit it, or wore down what it rides on.
                let rides = area.owner.and_then(|(k, _)| {
                    let i = usize::try_from(k ^ (1 << 40)).ok()?;
                    vehicles.get(i)?.id
                });
                let others =
                    area.others || rides.is_some_and(|id| self.struck_by_others.contains(&id));
                let mut bodies: Vec<(Who, Body, Vec3)> = Vec::new();
                if f.player.driving.is_none() && !self.untouchable() {
                    let p = f.player.character.position;
                    bodies.push((Who::Her, Body::Human, along(p, p + Vec3::Y * 1.8, c)));
                }
                for (j, n) in f.people.npcs.iter().enumerate() {
                    if n.alive {
                        let p = n.character.position;
                        let near = along(p, p + Vec3::Y * 1.8, c);
                        bodies.push((Who::Person(j), Body::Human, near));
                    }
                }
                for (i, v) in vehicles.iter().enumerate() {
                    if v.wrecked {
                        continue;
                    }
                    let Some(body) = v.id.and_then(|id| physics.vehicle_transform(id)) else {
                        continue;
                    };
                    let (lo, hi) = v.spec.bounds;
                    let local = body.inverse().transform_point3(c).clamp(lo, hi);
                    bodies.push((Who::Vehicle(i), Body::Car, body.transform_point3(local)));
                }
                let scale = |w: Who| match w {
                    Who::Her => hers,
                    Who::Person(j) => self.on_person(&f.people.npcs[j], Some(FIRE_KEY)),
                    Who::Vehicle(i) => blast_cell(table, &vehicles[i], Some(FIRE_KEY)),
                };
                let before = hurts.len();
                for (w, amount) in burnt(area, bodies, None, scale, dt) {
                    hurts.push((w, amount, c, others));
                }
                if hurts.len() > before && !area.hurt {
                    first.push((i, seen(c)));
                }
            }
        }
        // The player's word for it, once a fire, whether or not she was by
        // to see its first (0x8220D160).
        for (i, seen) in first {
            self.ignitors.areas[i].hurt = true;
            if seen {
                self.remarks.push(Remark::Fire);
            }
        }
        for (w, amount, at, others) in hurts {
            match w {
                Who::Her => {
                    // No `Damage` line: the 360 names the fire itself as
                    // its speaker (0x822882C0 of 0x8220CC30's record), which
                    // has no voice. Her health falling is what she cries
                    // out at ([`Remark::Worn`]).
                    let said = self.remarks.len();
                    self.hurt_player(f, amount, Some(at));
                    if self.remarks.get(said) == Some(&Remark::Hurt) {
                        self.remarks.truncate(said);
                    }
                }
                Who::Person(j) => {
                    // Whose fire it is is not kept, but that it is another's
                    // strike's (inferred): a casualty is nobody's.
                    let n = &mut f.people.npcs[j];
                    n.how = crate::npc::How::Fire;
                    let was = n.account();
                    n.hurt(amount, Vec3::ZERO);
                    if others {
                        n.not_hers(was);
                    } else {
                        n.casualty_not_hers(was);
                    }
                }
                Who::Vehicle(i) => {
                    let v = &mut f.vehicles[i];
                    if others {
                        (self.blame, self.others_strike) = (Blame::NotHers, true);
                    }
                    self.hurt_vehicle(f.physics, v, i, amount);
                    (self.blame, self.others_strike) = (Blame::Hers, false);
                }
            }
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    }

    fn effect(&mut self, e: Effect, seconds: f32) {
        self.effects.push((e, seconds, seconds));
    }

    /// Sets off the muzzle flash a gun of `feel` names
    /// (`MuzzleFlashTemplate`) at `at`, turned `turn` as its muzzle's node
    /// is (0x82283A10). False if it names none, for the alpha's own.
    fn flash_fx(&mut self, feel: Option<Feel>, at: Vec3, turn: Option<Quat>) -> bool {
        let Some(flash) = feel.and_then(|f| f.flash) else {
            return false;
        };
        self.flashes.0 += 1;
        self.game_fx.push(GameFx {
            template: FxTemplate::Id(flash),
            at,
            hold: None,
            turn,
            owner: None,
            surface: None,
        });
        true
    }

    /// Shows `e` for `seconds`, for what isn't the fight's (a boat's
    /// spray).
    pub fn show(&mut self, e: Effect, seconds: f32) {
        self.effect(e, seconds);
    }

    /// A gun firing from `from` along `dir`, its template's `feel` if
    /// known: its muzzle flash (the game's effect its template names,
    /// else the alpha's own flash `size` metres long) and its shot.
    /// A gun of `feel` fired from `from` along `dir`, its muzzle's node
    /// turned `turn` in the world: its flash, its spent
    /// case thrown out at `case` (its `ShellEjectTemplate`'s effect, where
    /// its model's case node is known), and its shot's sound: the hero's
    /// (`shooter` `None`) or someone else's, by their number.
    fn gun_fired(
        &mut self,
        feel: Option<Feel>,
        (from, case): (Vec3, Option<Case>),
        (dir, turn): (Vec3, Option<Quat>),
        size: f32,
        shooter: Option<u32>,
    ) {
        if let (Some(shell), Some(case)) = (feel.and_then(|f| f.shell), case) {
            self.cases += 1;
            self.game_fx.push(GameFx {
                template: FxTemplate::Id(shell),
                at: case.at,
                hold: None,
                turn: Some(case.turn),
                owner: None,
                surface: None,
            });
        }
        // A flash that is a blast of its own (a tank gun's, the
        // artillery's): it goes off at the muzzle, ahead of the shot.
        if let Some(b) = feel.and_then(|f| f.flash_blast) {
            self.muzzle_blasts
                .push((b, from, m2_engine::blast_cover::heading(dir)));
        }
        if !self.flash_fx(feel, from, turn) {
            self.flashes.1 += 1;
            self.effect(
                Effect::Flash {
                    at: from,
                    dir,
                    size,
                },
                FLASH_TIME,
            );
        }
        let set = feel.and_then(|f| f.sound_set);
        let npc = shooter.is_some();
        *self.shots.entry((set.unwrap_or(0), !npc)).or_default() += 1;
        if let Some(n) = shooter
            && self.shooters.entry(set.unwrap_or(0)).or_default().insert(n)
        {
            eprintln!(
                "combat: a soldier numbered {n} fires sound set {:08x}",
                set.unwrap_or(0)
            );
        }
        self.sounds.push(Sound::Shot {
            at: from,
            set,
            npc,
            shooter: shooter.unwrap_or(0),
        });
    }

    /// The shots fired so far by sound set, and the flashes, in a line.
    pub fn shots_line(&self) -> String {
        let sets: Vec<String> = self
            .shots
            .iter()
            .map(|(&(set, hero), n)| format!("{set:08x}{} {n}", if hero { " (hero)" } else { "" }))
            .collect();
        let shooters: Vec<String> = self
            .shooters
            .iter()
            .map(|(set, who)| format!("{set:08x} {}", who.len()))
            .collect();
        format!(
            "shots by sound set: {} (others firing: {}); flashes: {} the game's, {} the \
             alpha's own; cases {}; impacts {} by surface ({} of them by the particle table),              {} generic ({})",
            if sets.is_empty() {
                "none".to_owned()
            } else {
                sets.join(", ")
            },
            if shooters.is_empty() {
                "none".to_owned()
            } else {
                shooters.join(", ")
            },
            self.flashes.0,
            self.flashes.1,
            self.cases,
            self.impacts.0,
            self.table_impacts,
            self.impacts.1,
            self.impact_kinds
                .iter()
                .map(|(t, n)| format!("{} {n}", t.trim_start_matches("global_particle_impact_")))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    /// What a round from `from` along `dir` striking the world `t` metres
    /// on throws up ([`strike_world`](Self::strike_world)): the word of the
    /// surface it struck, and whether the particle table decided its
    /// effect (for `--impact-check`).
    pub fn impact_probe(
        &mut self,
        physics: &Physics,
        from: Vec3,
        dir: Vec3,
        t: f32,
    ) -> (u32, bool) {
        let before = self.table_impacts;
        let surface = physics
            .cast_ray_surface(from, dir, t + 0.05)
            .map_or(0, |(.., surface)| surface);
        self.strike_world(physics, from, dir, t);
        self.game_fx.clear();
        self.others_fx.clear();
        (surface, self.table_impacts > before)
    }

    /// A round from `from` along `dir` striking the world `t` metres on:
    /// it throws up the impact for what the triangle it struck is made of
    /// ([`m2_engine::surface::bullet_impact`]), and this is what it
    /// struck, if one of the scene's.
    fn strike_world(
        &mut self,
        physics: &Physics,
        from: Vec3,
        dir: Vec3,
        t: f32,
    ) -> Option<StaticKey> {
        let (key, surface) = physics
            .cast_ray_surface(from, dir, t + 0.05)
            .map_or((None, 0), |(_, _, key, surface)| (key, surface));
        let at = from + dir * (t - IMPACT_BACK).max(0.0);
        self.hit_events.push(Hit {
            at,
            round: self.firing,
            kind: 0,
            struck: Struck::Static(key, surface),
            cell: None,
        });
        // The particle table's effect for the surface struck by a bullet
        // first: a surface's word is a `ParticleKey` (`TERRAIN_GRASS` is
        // the table's `Terrain_grass` row; names hash without case), and
        // the table decides the terrain's, water's and vegetation's. An
        // empty cell gives nothing of the table's (0x8218B410 starts no
        // effect when the cell is 0): the surface's own pick stands there
        // ([`m2_engine::surface::bullet_impact`]), as walls and metal
        // still throw up their sparks in the game by another way.
        let bullet = m2_assets::name_hash("Bullet");
        if let Some(effect) = self
            .particle_table
            .as_ref()
            .filter(|_| surface != 0)
            .and_then(|t| t.get_exact(surface, bullet))
        {
            self.impacts.0 += 1;
            self.table_impacts += 1;
            self.game_fx.push(GameFx {
                template: FxTemplate::Hash(effect),
                at,
                hold: None,
                turn: None,
                owner: None,
                surface: None,
            });
            return key;
        }
        let (template, named) = m2_engine::surface::bullet_impact(surface);
        if named {
            self.impacts.0 += 1;
        } else {
            self.impacts.1 += 1;
        }
        *self.impact_kinds.entry(template).or_default() += 1;
        self.show_fx(template, at);
        key
    }

    /// Sets off the effects template `name` shows at `at`, once.
    pub fn show_fx(&mut self, name: &str, at: Vec3) {
        self.game_fx.push(GameFx {
            template: FxTemplate::Name(name.to_owned()),
            at,
            hold: None,
            turn: None,
            owner: None,
            surface: None,
        });
    }

    /// Keeps the effects template `name` shows going at `at` for source
    /// `key` (see [`GameFx`]).
    fn hold_fx(&mut self, name: &str, at: Vec3, key: u64) {
        self.game_fx.push(GameFx {
            template: FxTemplate::Name(name.to_owned()),
            at,
            hold: Some(key),
            turn: None,
            owner: None,
            surface: None,
        });
    }

    /// The scripts start effect `effect` (a template's name hash) on her
    /// thrown marker `guid`: whether it is one of hers. From the 360
    /// scripts: `MrxSupportDesignatorSmoke` starts the call's colour on the
    /// smoke grenade once the call is taken, on hardpoint 0x16516BB1 of its
    /// model (0x8222FA68), which is not looked up here: it smokes from
    /// where it lies, upright (inferred).
    pub fn marker_smokes(&mut self, guid: u32, effect: u32) -> bool {
        let Some(t) = self.thrown.iter_mut().find(|t| t.guid == Some(guid)) else {
            return false;
        };
        t.smoking = Some(effect);
        let at = t.at;
        self.game_fx.push(GameFx {
            template: FxTemplate::Hash(effect),
            at,
            hold: None,
            turn: None,
            owner: Some((prop_owner(guid), Vec3::ZERO, Quat::IDENTITY)),
            surface: None,
        });
        true
    }

    /// The scripts take her thrown marker `guid` away (10 s after its smoke
    /// starts, or at once where the call is refused): the smoke started on
    /// it, to be stopped. In the 360 code the removal takes the smoke's
    /// object, linked to the marker, along (0x82259B78, 0x82409E30); its
    /// effect's record goes with it (0x82404390), and an effect gives off
    /// only in a frame in which its record is there (0x8240ADF8).
    pub fn marker_gone(&mut self, guid: u32) -> Option<u32> {
        let i = self.thrown.iter().position(|t| t.guid == Some(guid))?;
        self.thrown.remove(i).smoking
    }

    /// Template `name` comes into being at `at`: shown if it is a marker
    /// smoke ([`fx::MARKER_SMOKES`]), as a refused call's is; whether it
    /// was.
    pub fn smoke_spawned(&mut self, name: &str, at: Vec3) -> bool {
        let smoke = fx::MARKER_SMOKES
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name));
        if smoke {
            self.state_shows(None, vec![(m2_assets::name_hash(name), at)]);
        }
        smoke
    }

    /// Object `guid` is taken out of the world: the effects started on it,
    /// by a script or by its model's states, that are still to be set off
    /// are not, and the fires of those set off go. (Their particles:
    /// [`crate::particles::ParticleDraw::object_gone`].)
    pub fn object_gone(&mut self, guid: u32) {
        let on = [prop_owner(guid), prop_state_owner(guid)];
        // `others_fx` holds places in this list: they move up with it.
        let others = std::mem::take(&mut self.others_fx);
        let (mut place, mut kept) = (0, 0);
        self.game_fx.retain(|fx| {
            let keep = fx.owner.is_none_or(|(o, _, _)| !on.contains(&o));
            if keep {
                if others.contains(&place) {
                    self.others_fx.insert(kept);
                }
                kept += 1;
            }
            place += 1;
            keep
        });
        for owner in on {
            self.ignitors.stop(owner, None);
        }
    }

    /// [`state_shows`](Self::state_shows); `others`: of a prop another's
    /// strike hurt last, so the fires among them are not hers.
    pub fn state_shows_of(&mut self, on: Option<u32>, shows: Vec<(u32, Vec3)>, others: bool) {
        let from = self.game_fx.len();
        self.state_shows(on, shows);
        if others {
            self.others_fx_from(from);
        }
    }

    /// Shows `shows`, what a part state of prop `on`'s model starts (effect
    /// template name hash, where: [`crate::props::Props::state_effects`]),
    /// each running as long as its template says, or until the prop is
    /// taken away. From the 360 code: a state's `StartEmitter` (0x8222FA30)
    /// is the scripts' (0x8222FA68), linking the effect to the object.
    /// `None`: on nothing the scripts can take away.
    pub fn state_shows(&mut self, on: Option<u32>, shows: Vec<(u32, Vec3)>) {
        let owner = on.map(|e| (prop_state_owner(e), Vec3::ZERO, Quat::IDENTITY));
        for (effect, at) in shows {
            self.game_fx.push(GameFx {
                template: FxTemplate::Hash(effect),
                at,
                hold: None,
                turn: None,
                owner,
                surface: None,
            });
        }
    }

    /// The objects the effects a model's state started came into being
    /// as (template, where): each heard as its template says
    /// ([`Sound::Created`]).
    pub fn created(&mut self, created: Vec<(u32, Vec3)>) {
        self.sounds.extend(
            created
                .into_iter()
                .map(|(template, at)| Sound::Created { at, template }),
        );
    }

    /// A pickup of `template` was taken at `at`: heard ([`Sound::Taken`]).
    pub fn taken(&mut self, at: Vec3, template: u32) {
        self.sounds.push(Sound::Taken { at, template });
    }

    /// A building of template `template` comes apart at `at`, its
    /// model's `CollapseState` sending `messages` (message, second
    /// operand: [`crate::props::Props::state_messages`]): heard as its
    /// sound set answers them ([`Sound::ObjectEvent`]), else with the
    /// alpha's rumble standing in ([`Sound::Collapse`]).
    pub fn collapse(&mut self, at: Vec3, template: u32, messages: &[(u32, u32)]) {
        for &(message, param) in messages {
            self.sounds.push(Sound::ObjectEvent {
                at,
                template,
                message,
                param,
            });
        }
        self.sounds.push(Sound::Collapse(at));
    }

    /// A building whose world box is `b` comes down: those it catches
    /// are hurt and knocked down at the next step
    /// ([`Combat::collapse_step`]). `others`: another's strike brought it
    /// down.
    pub fn collapse_catches(&mut self, b: CollapseBox, others: bool) {
        self.collapses.push((b, others));
    }

    /// What of [`game_fx`](Self::game_fx) was asked from index `from` on
    /// was set off by another's strike.
    pub fn others_fx_from(&mut self, from: usize) {
        self.others_fx.extend(from..self.game_fx.len());
    }

    /// A blast's push threw `things`; `others`: another's strike's. Whom
    /// they hit is then not held against her, for as long as such a
    /// strike's owner is a suspect (15 s, 0x822F1A60).
    ///
    /// Inferred: a thrown thing is tied to the strike that threw it. The
    /// 360 picks who did a collision from the suspects (0x822F2AE0,
    /// 0x822F1FB0) and keeps no such tie.
    pub fn threw(&mut self, things: Vec<StaticKey>, others: bool) {
        for key in things {
            if others {
                let seconds = m2_engine::stimulus::NoiseClass::Five.seconds();
                self.others_threw.insert(key, seconds);
            } else {
                self.others_threw.remove(&key);
            }
        }
    }

    /// Another's strike set off the placed mine at `at`: the explosion its
    /// script spawns there a moment later is not hers, for as long as such a
    /// strike's owner is a suspect (15 s, 0x822F1A60).
    ///
    /// Inferred, as [`threw`](Self::threw): the 360 keeps no such tie.
    pub fn others_mine(&mut self, at: Vec3) {
        let seconds = m2_engine::stimulus::NoiseClass::Five.seconds();
        self.others_mines.push((at, seconds));
    }

    /// Whether an explosion a script spawns at `at` is such a mine's, which
    /// it uses up.
    pub fn take_others_mine(&mut self, at: Vec3) -> bool {
        /// The script spawns it where the mine's object lies: as good as
        /// the same place, metres.
        const SAME: f32 = 0.1;
        let mine = self.others_mines.iter();
        let mine = mine.enumerate().find(|(_, m)| m.0.distance(at) < SAME);
        let Some(k) = mine.map(|(k, _)| k) else {
            return false;
        };
        self.others_mines.swap_remove(k);
        true
    }

    /// Of each building come down, whether another's strike did it.
    #[cfg(test)]
    pub fn collapses_of_others(&self) -> Vec<bool> {
        self.collapses.iter().map(|c| c.1).collect()
    }

    /// Of each blast still to go off, whether it is held against her.
    #[cfg(test)]
    pub fn fuses_hers(&self) -> Vec<bool> {
        self.fuses.iter().map(|f| f.3).collect()
    }

    /// Of each fire burning, whether another's strike lit it.
    #[cfg(test)]
    pub fn fires_of_others(&self) -> Vec<bool> {
        self.ignitors.areas.iter().map(|a| a.others).collect()
    }

    /// Whether another's strike threw `key` of late ([`Self::threw`]).
    pub fn thrown_by_others(&self, key: StaticKey) -> bool {
        self.others_threw.contains_key(&key)
    }

    /// Who the buildings come down since the last step catch.
    ///
    /// From the 360 code (0x823977C8, run from the physics events' handler
    /// 0x82205620 for a kind-6 object's collapse message, 0xDE60C8E2 or
    /// 0x020F0FBA): the bodies in the collapsing object's box widened
    /// [`COLLAPSE_REACH`] metres across and above are looked for; each its
    /// coming-down meets takes the damage table's `ExplosionLarge`
    /// (0xDC0A895F) cell for it times [`COLLAPSE_DAMAGE`] (not limp bodies
    /// or kind 0xE); a person (kind 1) is also knocked down, for
    /// [`m2_engine::durability::KNOCKDOWN_SECONDS`] through 0x82423848.
    /// Who it meets: [`collapse_catches_at`].
    fn collapse_step(&mut self, f: &mut Field<'_>) {
        let key = Some(m2_assets::name_hash("ExplosionLarge"));
        for (c, others) in std::mem::take(&mut self.collapses) {
            let capsule = |m: &m2_engine::on_foot::HumanMotion| {
                (
                    m.capsule_radius,
                    m.capsule_height.max(2.0 * m.capsule_radius),
                )
            };
            for j in 0..f.people.npcs.len() {
                let n = &f.people.npcs[j];
                if !n.alive || !collapse_catches_at(&c, n.character.position, capsule(&n.motion)) {
                    continue;
                }
                let own = self.on_person(n, key);
                let r = self.knock_rng.unit();
                let seconds = m2_engine::melee::knockdown_seconds(
                    m2_engine::durability::KNOCKDOWN_SECONDS,
                    false,
                    r,
                );
                let n = &mut f.people.npcs[j];
                eprintln!(
                    "collapse: catches person {:08x}: {:.0} damage, down {seconds:.1} s",
                    n.spawn.unwrap_or(0),
                    COLLAPSE_DAMAGE * own
                );
                // Who brought it down is not kept, but that another's strike
                // did (inferred): nobody's casualty.
                n.how = crate::npc::How::Collapse;
                let was = n.account();
                n.hurt(COLLAPSE_DAMAGE * own, Vec3::ZERO);
                if others {
                    n.not_hers(was);
                } else {
                    n.casualty_not_hers(was);
                }
                n.knock_down_for(seconds, Vec3::ZERO);
            }
            let her = f.player.character.position;
            if f.player.driving.is_none()
                && f.player.landed
                && collapse_catches_at(&c, her, capsule(&f.player.motion))
            {
                let hers = self.hero_damage.explosion_large;
                let lost = self.hurt_player(f, COLLAPSE_DAMAGE * hers, None);
                eprintln!("collapse: catches her: {lost:.0} lost");
                let r = self.knock_rng.unit();
                let seconds = m2_engine::melee::knockdown_seconds(
                    m2_engine::durability::KNOCKDOWN_SECONDS,
                    HER_PLAYER_RECORD,
                    r,
                );
                self.knock_her_down(f, seconds);
            }
        }
    }

    /// The building of `template` that came apart at `at` is down, its
    /// model leaving its `CollapseState` and sending `messages` there:
    /// heard as its sound set answers them, with nothing standing in.
    pub fn collapse_ended(&mut self, at: Vec3, template: u32, messages: &[(u32, u32)]) {
        for &(message, param) in messages {
            self.sounds.push(Sound::ObjectEvent {
                at,
                template,
                message,
                param,
            });
        }
    }

    /// Something that doesn't come down as a building does breaks at
    /// `at`: heard as its template's `SoundKey` `key` says.
    pub fn broke(&mut self, at: Vec3, key: u32) {
        self.sounds.push(Sound::Break { at, key });
    }

    /// Two things met at `at`, heard as the sound table's cue `key` at
    /// `level`, of `priority`, a round's hit when `hit`
    /// ([`Sound::Contact`]).
    pub fn contact(&mut self, at: Vec3, key: u32, level: f32, priority: f32, hit: bool) {
        self.sounds.push(Sound::Contact {
            at,
            key,
            level,
            priority,
            hit,
        });
    }

    /// Where she is a target: her chest, or `None` while down, flying or
    /// not yet landed.
    /// Her threat point ([`TARGET_HEIGHT`] over her feet), while she is
    /// on foot in play and not down.
    pub fn target(&self, field_player: &Player, playing: bool) -> Option<Vec3> {
        (playing && field_player.landed && self.down <= 0.0)
            .then(|| field_player.character.position + Vec3::Y * TARGET_HEIGHT)
    }

    /// One fixed tick: her weapons, the soldiers' shots, projectiles,
    /// health and effects.
    pub fn step(&mut self, f: &mut Field<'_>, trigger: Trigger, dt: f32) {
        self.decals.frame(dt);
        // Civilians worn down to a casualty last frame go down now
        // (0x822D9C10), by the knockdowns' stream.
        f.people.casualties_down(&mut self.knock_rng);
        // The guns' muzzle blasts (their flashes' own `Explosive`): each
        // reaches only within its `Arc` of the shot's heading.
        for (b, at, facing) in std::mem::take(&mut self.muzzle_blasts) {
            eprintln!("blast: muzzle blast {:08x} ({} degrees)", b.template, b.arc);
            self.blast_cone = Some((b.arc, facing));
            self.explode_keyed(f, at, Some(b), b.key);
            self.blast_cone = None;
        }
        // Locked, the trigger does nothing (and a burst stops).
        let trigger = if self.fire_lock {
            Trigger {
                fire: false,
                ..trigger
            }
        } else {
            trigger
        };
        // Nor does it in a jump, a fall or a landing, nor the thrown
        // weapon's button or the detonator: the one place this is asked
        // ([`Trigger::in_action`]). An emplaced gun is not her on foot.
        let may_fire = self.manned.is_some() || f.player.lets_fire();
        let trigger = trigger.in_action(may_fire);
        self.her_vehicle_wrecked(f);
        self.her_death_exit(f, dt);
        for damage in std::mem::take(&mut self.pending_hurt) {
            let before = self.hp;
            let lost = self.hurt_player(f, damage, None);
            eprintln!(
                "hurt: {damage:.1} dealt her: health {before:.1} -> {:.1} (lost {lost:.1}, clamp {}, dead {})",
                self.hp,
                self.health_clamp,
                self.hp < crate::death::DEATH_BELOW
            );
        }
        // A fall that hurt her ([`m2_engine::on_foot::fall_impact`]).
        if let Some(fell) = f.player.fell.take() {
            self.hurt_player(f, fell.damage, None);
        }
        self.went_off.clear();
        self.went_off_as.clear();
        self.struck.clear();
        self.part_blasts(f);
        if let Some(i) = self.wreck_due.take()
            && let Some(v) = f.vehicles.get_mut(i)
        {
            self.wreck(f.physics, v, i);
        }
        self.others_threw.retain(|_, left| {
            *left -= dt;
            *left > 0.0
        });
        self.others_mines.retain_mut(|(_, left)| {
            *left -= dt;
            *left > 0.0
        });
        self.collapse_step(f);
        self.knocked_step(f, dt);
        self.burn(f, dt);
        if std::mem::take(&mut self.sank_dead) {
            self.hurt_player_as(f, SANK_OUT, None, false);
        }
        if let Some(event) = self.health_stage.step(self.hp / self.max_hp.max(1.0)) {
            self.remarks.push(Remark::Worn(event));
        }
        // Up again (revived, respawned, or put on her feet by a script):
        // her limp body goes. The state table's `Resurrect` leads from
        // `Die` and `Dead` straight to `Upright` `Idle`.
        if !f.player.down
            && let Some(id) = f.player.ragdoll.take()
        {
            f.physics.remove_ragdoll(id);
        }
        for e in &mut self.effects {
            e.1 -= dt;
        }
        self.effects.retain(|e| e.1 > 0.0);
        self.fly_tracers(dt);
        // The gun's cooldown carries while the trigger is held and stops at
        // 0 while it is up (the 360's gun update, 0x8227F958).
        self.reload = m2_engine::weapons::gun_cool(self.reload, dt, trigger.fire);
        self.mg_reload -= dt;
        self.bomb_reload -= dt;
        let feel = self.rifle.feel;
        self.bloom
            .settle(&feel, dt, self.rifle.gap, trigger.fire, f.player.aiming);
        self.quiet += dt;
        self.motion_blur = self.survival_blur(dt);

        if self.down > 0.0 {
            if !(self.scripted_health && self.fanfare_waiting) {
                self.down -= dt;
            }
            // The scripts revived her: up at once, with their health.
            if self.revive_hp.is_some() {
                self.down = 0.0;
            }
            if self.down <= 0.0 {
                // Their revive needs no `Hero.OnDeath` from us: their own
                // death handlers ran.
                match self.revive_hp.take() {
                    Some(hp) => {
                        self.hp = hp.clamp(1.0, self.max_hp);
                        self.revived_by_scripts = Some(true);
                    }
                    None => {
                        self.hp = self.max_hp;
                        self.revived = true;
                        self.revived_by_scripts = Some(false);
                        if self.scripted_health {
                            eprintln!(
                                "death: no revive from the scripts in {} s: the alpha stands her up",
                                crate::death::SCRIPTS_WAIT
                            );
                        }
                    }
                }
                f.player.down = false;
                f.player.aiming = false;
                f.player.firing = false;
            }
        } else if !self.scripted_health {
            self.heal(f.player.driving.is_some(), dt);
        }

        let on_foot = f.player.landed && f.player.driving.is_none() && self.down <= 0.0;
        // Staggering from a blast she uses none of her weapons, and a reload
        // or anything else under way with them is cut short
        // ([`crate::player::Player::staggers_long`]).
        let on_foot = on_foot && !f.player.staggers_long();
        // At an emplaced gun: it fires, and nothing she carries.
        let on_foot = match self.manned {
            Some(_) if f.player.driving.is_none() && self.down <= 0.0 => {
                self.manned_step(f, trigger.fire);
                false
            }
            _ => on_foot,
        };
        // Asked for a launcher: whichever she carries in its place.
        match (trigger.select, self.second) {
            (Some(Weapon::Rifle), _) => self.weapon = Weapon::Rifle,
            (Some(_), Some(w)) => self.weapon = w,
            _ => {}
        }
        f.player.launcher = self.weapon == Weapon::Rpg;
        // Her weapons put away she holds nothing: the pose, the gaits and
        // the jump are the table's unarmed rows for her.
        f.player.in_hand = if f.player.holstered {
            crate::held::InHand::NOTHING
        } else {
            self.in_hand()
        };
        // A clip changed starts her reload clip over her upper body, and
        // the rifle's change lasts as long as it (playtest 8: only the
        // reload's sound was heard).
        // Her clips' events, read by name as the 360's weapon handler
        // (0x82280930) and the game loop's melee check (0x8222B1A0) read
        // the event queue.
        let posted = f.player.take_events();
        let heard = |name: &str| posted.iter().any(|p| p.eq_ignore_ascii_case(name));
        // Not while the scripts keep her weapons away (0x82284FA0: her
        // flag 0x10, `Human.DisableWeapons`).
        // An empty rifle, rounds to spare and the trigger pulled, but no
        // reload under way: say once what holds it back (OilCon050,
        // nightly 2026-12-10: 220 s aimed at a soldier 3 m off, 150
        // rounds, none fired and no reload begun).
        let held_back = (self.weapon == Weapon::Rifle
            && trigger.fire
            && self.rifle_rounds.clip == 0
            && self.rifle_rounds.stored > 0
            && self.changing.is_none())
        .then(|| {
            reload_held_back(ReloadGates {
                landed: f.player.landed,
                driving: f.player.driving.is_some(),
                down: self.down > 0.0,
                holstered: f.player.holstered,
                designator: self.designator,
                cooling: self.reload > 0.0,
                throwing: self.throw_in.is_some(),
                bashing: self.bash_in.is_some(),
            })
        })
        .flatten();
        if held_back != self.held_back {
            if let Some(why) = held_back {
                eprintln!("combat: her empty rifle's reload is held back: {why}");
            }
            self.held_back = held_back;
        }
        if self.change_clip(trigger, on_foot && !f.player.holstered, dt)
            && let Some(length) = f.player.start_reload(self.rifle.clip_name)
            && self.changing.is_some()
        {
            self.changing = Some(length);
        }
        // The reload is done when her clip says so (a clip with neither
        // event finishes at its end). From the 360 code (0x82280930):
        // `reloadweapon` (message 0x68C8D46E) finishes it (0x822853F8);
        // `weaponshowmag` (0x019FE797), the new magazine shown, starts an
        // instant reload (0x82285548 with its second argument set), which
        // fills the clip and clears the reloading flag there and then, so
        // the rest of the clip plays with her gun ready.
        if self.changing.is_some() && (heard("weaponshowmag") || heard("reloadweapon")) {
            eprintln!("event: her reload is done ({posted:?})");
            self.clip_changed();
        }
        // `createexplosiveprop`: the explosive appears in her hand
        // ([`HeldItem`]); it stays there while she grabs, holds or throws,
        // and is gone once none of those is under way.
        if on_foot && self.held_item.is_none() && heard("createexplosiveprop") {
            self.take_in_hand();
            eprintln!(
                "event: createexplosiveprop, {:?} in her hand",
                self.held_item
            );
        }
        if !may_fire {
            self.cut_in_hand(f.player);
        }
        if !on_foot
            || (self.throw_in.is_none()
                && !self.grab_pending
                && f.player.throwing.is_none()
                && f.player.grabbing.is_none())
        {
            // Let go of before it appeared: none taken.
            self.held_item = None;
            self.ammo_due = false;
        }
        // Each step of a throw from the grab to the release: whether the
        // item was in her hand ([`ThrowWatch`]).
        if on_foot && (self.grab_pending || self.throw_in.is_some()) {
            self.throw_watch
                .get_or_insert_with(ThrowWatch::default)
                .step(self.held_item.is_some());
        } else if self.throw_in.is_none() && !self.grab_pending {
            self.throw_watch = None;
        }
        // `releasegrenade`: the grenade leaves her hand; knocked down or in
        // a vehicle by then, she never let go. A throw whose clip ended
        // without it never lets go either.
        if self.throw_in.is_some() {
            if heard("releasegrenade") {
                eprintln!("event: releasegrenade, the throw lets go");
                self.throw_in = None;
                if on_foot {
                    let hand = Self::hand_of(f, self.held_item);
                    match self.held_item {
                        Some(h) => eprintln!(
                            "throw: lets go of {:?} from her {} hand; {}",
                            h.what,
                            if h.left { "left" } else { "right" },
                            Self::hands_line(f)
                        ),
                        None => eprintln!("throw: lets go of nothing held"),
                    }
                    let raised = Self::raised_hand(f);
                    let watch = self.throw_watch.take().unwrap_or_default();
                    eprintln!("{}", watch.line(self.held_item, raised));
                    self.throw(f, hand);
                }
            } else if f.player.throwing.is_none() {
                self.throw_in = None;
            }
        }
        // A grab cut short this step still holds off the switch below.
        let grabbed = self.grab_pending;
        self.end_cut_throw(f.player, on_foot);
        // The detonate clip's weapon event fires the detonator, which sets
        // the charges off (0x82280930 fires the weapon in use on
        // `fireweapon` or `releasegrenade`; `Weapon_Fire` 0x82284678 posts
        // the detonation for a weapon of kind 2). A clip that ends without
        // one sets them off at its end (invented).
        if self.detonate_pending {
            let fired = heard("fireweapon") || heard("releasegrenade");
            if fired || f.player.detonating.is_none() {
                eprintln!(
                    "event: {}, the charges go off",
                    if fired {
                        "fireweapon"
                    } else {
                        "detonate clip over"
                    }
                );
                self.detonate_pending = false;
                self.detonate(f);
            }
        }
        // `meleebash` / `MeleeBashLow`: the blow lands, high or low.
        if let Some((_, low)) = self.bash_in {
            let high = heard("meleebash");
            let down = heard("MeleeBashLow");
            if high || down {
                eprintln!(
                    "event: {}, the bash lands",
                    if down { "MeleeBashLow" } else { "meleebash" }
                );
                self.bash_in = None;
                if on_foot {
                    self.bash(f, down || (low && !high));
                }
            } else if f.player.bashing.is_none() {
                self.bash_in = None;
            }
        }
        let throwing = self.throw_in.is_some() || f.player.throwing.is_some();
        let bashing = self.bash_in.is_some() || f.player.bashing.is_some();
        if on_foot && !throwing && !bashing {
            // One shot a pull for a gun whose `FireType` says so.
            let semi = match self.weapon {
                Weapon::Rifle => self.rifle.semi,
                _ => self.launcher.semi,
            };
            // A clip's `fireweapon` fires what she holds, as the trigger
            // does (the weapon handler 0x82280930: the weapon she is
            // firing, which entering a jump or a fall clears, 0x82282B48).
            let fired_by_clip = may_fire && heard("fireweapon");
            if fired_by_clip {
                eprintln!("event: fireweapon, her weapon fires");
            }
            let pulled = (trigger.fire && !(semi && self.fire_held)) || fired_by_clip;
            if pulled && self.reload <= 0.0 && self.changing.is_none() {
                match self.weapon {
                    Weapon::Rifle => {
                        // As many shots as the 360's shot loop fires this
                        // frame: an automatic gun keeps its full rate at
                        // any frame rate (0x82283A10).
                        let shots = m2_engine::weapons::gun_shots(
                            &mut self.reload,
                            self.rifle.gap,
                            self.rifle_rounds.clip,
                            !self.fire_held,
                            !self.rifle.semi,
                        );
                        for _ in shots {
                            self.player_shoot(f);
                        }
                    }
                    Weapon::Rpg => self.launch(f),
                    Weapon::GrenadeLauncher => self.lob(f),
                }
            }
            // Not between the grab and the throw: what she grabbed is what
            // goes (invented; the 360's test is not traced).
            if trigger.next_explosive && !grabbed && self.throwables.len() > 1 {
                self.next_explosive();
            }
            if trigger.detonate && !self.detonate_pending {
                if f.player.start_detonate() {
                    self.detonate_pending = true;
                } else {
                    self.detonate(f);
                }
            }
            // The grenade in hand goes as the button comes up.
            if self.grab_pending {
                match f.player.grab_step(trigger.throw_held) {
                    Some(true) => {
                        self.grab_pending = false;
                        match f.player.start_throw() {
                            Some(release) => self.throw_started(release),
                            None => self.throw(f, None),
                        }
                    }
                    Some(false) => {}
                    None => self.grab_pending = false,
                }
            }
            let left = self.explosives(self.explosive);
            if trigger.throw
                && !self.grab_pending
                && self.reload <= 0.0
                && (self.to_throw || left > 0)
            {
                if self.to_throw {
                    self.to_throw = false;
                    self.throwing_designator = true;
                } else {
                    // Taken as it appears in her hand, or as it goes.
                    self.ammo_due = true;
                }
                self.reload = THROW_GAP;
                // Taken in hand first where she has the grab; without
                // her throw clip, it goes at once.
                if f.player.start_grab() {
                    self.grab_pending = true;
                } else {
                    match f.player.start_throw() {
                        Some(release) => self.throw_started(release),
                        None => self.throw(f, None),
                    }
                }
            }
            if takes_bash(trigger.melee, f.player.can_bash(), self.bash_in.is_some()) {
                let low = Self::low_blow(f);
                // Without her bash clip, it lands at once.
                match f.player.start_bash(low) {
                    Some(hit) => self.bash_in = Some((hit, low)),
                    None => self.bash(f, low),
                }
            }
        }
        // Her seat is the one she got in by (or slid over to); no key
        // moves her to another (the 360 has none).
        if f.player.driving.is_none() {
            self.seat = 0;
        }
        if f.player.driving.is_none() {
            self.vehicle_gun = 0;
        }
        if self.down <= 0.0 {
            self.gunners_fire(f, dt);
            self.crews_fire(f, dt);
            self.pilots_fire(f, dt);
        }
        // Fire fires the gun chosen with the switch: the main gun, or the
        // machine gun (as Aim does too). A seat with one gun fires it
        // wherever the switch stands.
        let vehicle = f.player.driving.and_then(|i| f.vehicles.get(i));
        let mg = vehicle.map_or(self.vehicle_gun, |v| {
            v.switched_gun(self.seat, self.vehicle_gun)
        }) == 1;
        // A passenger, or a gunner whose seat has no weapon, fires nothing.
        let armed = self.seat != NO_GUN;
        // The driver's guns (a tank's cannon and the machine gun beside
        // it) are the driver's alone: a gunner fires only her seat's
        // (playtest: in a tank's gunner's seat the switch offered the
        // cannon, and the other gun fired the driver's machine gun).
        // Nor has the driver of a gun jeep any: its gun is its gunner's
        // ([`ParkedVehicle::seat_fires`]).
        let drives = self.seat == 0 && vehicle.is_some_and(|v| v.seat_fires(0));
        if let Some(v) = vehicle.filter(|v| !v.seat_fires(self.seat))
            && trigger.fire
            && !self.fire_held
        {
            eprintln!(
                "seat: no weapon in her seat of the {}: her trigger fires nothing",
                v.spec.label
            );
        }
        if let Some(i) = f.player.driving
            && armed
            && self.down <= 0.0
            && trigger.fire
            && (if mg { self.mg_reload } else { self.reload }) <= 0.0
            && !self.mounted_fire(f, i, usize::from(mg))
            && drives
        {
            self.vehicle_fire(f, i, mg);
        }
        if let Some(i) = f.player.driving
            && armed
            && self.down <= 0.0
            && trigger.aim
            && self.mg_reload <= 0.0
            && !self.mounted_fire(f, i, 1)
            && drives
        {
            self.vehicle_fire(f, i, true);
        }
        // A bomb bay's bomb on the throw key (her explosive's), one a gap.
        if let Some(i) = f.player.driving
            && armed
            && self.down <= 0.0
            && trigger.throw
            && self.bomb_reload <= 0.0
        {
            self.drop_bomb(f, i);
        }
        // Her trigger let go in a vehicle: its spinning gun stops.
        if self.fire_held
            && !trigger.fire
            && let Some(id) = f
                .player
                .driving
                .and_then(|i| f.vehicles.get(i))
                .and_then(|v| v.id)
            && let Some(body) = f.physics.vehicle_transform(id)
        {
            self.sounds.push(Sound::TriggerUp {
                at: body.w_axis.truncate(),
                npc: false,
            });
        }
        self.fire_held = trigger.fire;
        let pulls = match (f.player.driving, &self.manned) {
            _ if self.down > 0.0 => None,
            (Some(i), _) => {
                let pulled = [trigger.fire && !mg, trigger.aim || (trigger.fire && mg)];
                Some(((i, self.seat), pulled))
            }
            (None, Some(m)) => Some(((usize::MAX, m.entity as usize), [trigger.fire, false])),
            _ => None,
        };
        self.mount_held = pulls.map_or([None; 2], |(at, on)| on.map(|on| on.then_some(at)));
        self.clock += dt;
        self.track_lock(f, dt);
        self.wire_hers(f);
        // The aim button crouches her; the trigger only raises the gun
        // ([`m2_engine::on_foot::GunUp`]), not while it is being loaded.
        // Changing the clip she stays crouched, as the 360's state table
        // has her (`Crouched` `ReloadIdle` and `ReloadRun`).
        f.player.aiming = on_foot && trigger.aim;
        f.player.firing = on_foot && trigger.fire && self.changing.is_none();

        // Soldiers' shots and grenades.
        let target = self.target(f.player, true);
        let mark = self.her_mark(f);
        self.warn_for(mark.map(|m| m.id), dt);
        for i in 0..f.people.npcs.len() {
            // Whom they go for, of another army, else her.
            let foe = f.people.npcs[i].foe_at;
            self.npc_aim_step(f, i, foe.or(target), dt);
            if std::mem::take(&mut f.people.npcs[i].fires) {
                // A blocker he shoots at stands still: no lead.
                let blocker = f.people.npcs[i].fire_at.take();
                let at = blocker.or(foe).or(target);
                self.npc_shoot(f, i, at, blocker.is_none());
            }
            let launches = std::mem::take(&mut f.people.npcs[i].launches);
            match self.npc_seek(f, i, mark, launches, dt) {
                Seek::Unguided if launches => self.npc_launch(f, i, foe.or(target), None),
                Seek::Fire(h) => {
                    let at = mark.map(|m| m.at).or(foe).or(target);
                    self.npc_launch(f, i, at, h);
                }
                _ => {}
            }
            if let Some(at) = f.people.npcs[i].throws.take() {
                self.npc_throw(f, i, at);
            }
            if std::mem::take(&mut f.people.npcs[i].melee) {
                self.npc_melee(f, i);
            }
        }
        self.fly(f, dt);
        self.burn_upturned(f, dt);
        self.burn_vehicles(f, dt);
        self.smoke_wrecks(f, dt);
        // What this step's wrecks started goes off at the start of the
        // next step's actions (above), after that step's physics: Xenia
        // phys8a-c, the explosions' level-only write lands a frame after
        // the launch, deferred while the world is locked and flushed
        // after its step (0x82644F18). q728p: fired here too, in the
        // death step, they landed with the launch.
    }

    /// Where shots start and the way the crosshair points: along the
    /// crosshair's line from where it passes her, so walls and slopes
    /// between the camera and her don't stop them.
    pub(crate) fn aim_ray(player: &Player) -> (Vec3, Vec3) {
        let (eye, dir) = (player.eye(), player.aim_forward());
        let past = (player.character.position - eye).dot(dir).max(0.0);
        (eye + dir * past, dir)
    }

    /// The point the crosshair is on (or a long way off along it), seen
    /// past vehicle `own`.
    pub fn aim_point(
        physics: &Physics,
        people: &People,
        player: &Player,
        own: Option<VehicleId>,
    ) -> Vec3 {
        let (eye, dir) = Self::aim_ray(player);
        let reach = round_reach(eye, dir);
        let far = cast_shot(physics, people, eye, dir, reach, None, own).map_or(reach, |h| h.0);
        eye + dir * far
    }

    /// The point emplaced gun `m` is aimed at while she mans it: where a
    /// line of [`SEAT_AIM_REACH`] from its muzzle along its aim, held
    /// within its turn, lands. From the 360 code: in a seat the reticle is
    /// put where a 500 m ray along the seat's weapon lands (0x8234E060).
    pub fn manned_aim_point(
        physics: &Physics,
        people: &People,
        player: &Player,
        m: &Manned,
    ) -> Vec3 {
        let aim = m.clamp(Self::aim_ray(player).1);
        let from = m.muzzle(aim);
        let hit = cast_shot(physics, people, from, aim, SEAT_AIM_REACH, None, None);
        from + aim * hit.map_or(SEAT_AIM_REACH, |h| h.0)
    }

    /// What a shot fired now would hit: the distance, and the person if
    /// one (for checking aim).
    pub fn aim_probe(
        physics: &Physics,
        people: &People,
        player: &Player,
    ) -> Option<(f32, Option<usize>)> {
        Self::aim_probe_past(physics, people, player, None)
    }

    /// [`Combat::aim_probe`] seen past vehicle `own`, the one she rides:
    /// along the line of its crosshair ([`Combat::aim_point`]).
    pub fn aim_probe_past(
        physics: &Physics,
        people: &People,
        player: &Player,
        own: Option<VehicleId>,
    ) -> Option<(f32, Option<usize>)> {
        let (from, dir) = Self::aim_ray(player);
        let reach = round_reach(from, dir);
        cast_shot(physics, people, from, dir, reach, None, own)
    }

    /// A weapon's muzzle in her hands, or her chest.
    fn muzzle(f: &Field<'_>, weapon: Option<&WeaponModel>) -> Vec3 {
        Self::muzzle_and_case(f, weapon).0
    }

    /// A weapon's muzzle in her hands (or her chest), and where its spent
    /// cases leave it (its model's [`EJECT`] node), if it has one.
    fn muzzle_and_case(f: &Field<'_>, weapon: Option<&WeaponModel>) -> (Vec3, Option<Case>) {
        let chest = f.player.character.position + Vec3::Y * 1.4;
        let (Some(w), Some((_, rig))) = (weapon, &f.player.model) else {
            return (chest, None);
        };
        let (nodes, _) = rig.posed();
        f.arsenal
            .in_hand(
                w,
                f.player.model_matrix(),
                &nodes,
                (f.arsenal.hand, f.arsenal.attach),
                rig.two_handed,
            )
            .map_or((chest, None), |m| {
                (m.transform_point3(w.muzzle), w.eject.map(|e| e.placed(m)))
            })
    }

    /// The clip of the gun in her hands, the rifle's or the launcher's:
    /// changed when she asks or once it is empty, while she holds it on
    /// foot with rounds to spare; put away or out of her hands, the change
    /// starts over next time. True when a change starts this tick; it ends
    /// when her reload clip's event says so ([`Self::clip_changed`]) or
    /// that clip ends, at once when no clip plays.
    fn change_clip(&mut self, trigger: Trigger, on_foot: bool, dt: f32) -> bool {
        let launcher = self.weapon == self.launcher.slot();
        let (r, size, set) = if launcher {
            let Some(r) = self.launcher_rounds else {
                self.changing = None;
                return false;
            };
            (r, self.launcher.clip.max(1), self.launcher.feel.sound_set)
        } else {
            (
                self.rifle_rounds,
                self.rifle.clip,
                self.rifle.feel.sound_set,
            )
        };
        let holding = on_foot && (launcher || self.weapon == Weapon::Rifle) && !self.designator;
        if !holding {
            self.changing = None;
            return false;
        }
        match &mut self.changing {
            Some(t) => {
                *t -= dt;
                if *t <= 0.0 {
                    self.clip_changed();
                }
            }
            // From the 360 code (0x82284FA0): a gun's clip short of full,
            // rounds to spare, its shot timer run out, and her hands free:
            // not mid-throw or blow. The gate reads only the gun in her
            // hands and its holder (the gun's flags +0x26/+0x32, timer
            // +0x2C, clip +0x30 against its template's +0x1C, the
            // holder's +0x2C bits 0x10 and 0x20); a smoke the scripts
            // handed her (`EquipDesignator`, 0x82290898) is a weapon of
            // its own, so it holds back no reload of the rifle she has
            // taken up and fires (OilCon050, nightly 2026-12-10: a smoke
            // waiting to be thrown kept her empty rifle unloaded). A hand-held
            // gun's reload is her animation's (0x82285548, flag 0x1000):
            // the caller plays her class's reload clip and the change
            // lasts as long as it. Inferred: with no clip to play it
            // finishes at once, as the 360's reloads that play nothing do.
            None if r.stored > 0
                && r.clip < size
                && (trigger.reload || r.clip == 0)
                && self.reload <= 0.0
                && self.throw_in.is_none()
                && self.bash_in.is_none() =>
            {
                self.changing = Some(0.0);
                self.sounds.push(Sound::Reload { set });
                return true;
            }
            None => {}
        }
        false
    }

    /// The change of clip is done (`Gun_ReloadDone` 0x82285118): the gun
    /// in her hands has a full clip from its spare rounds, and she may
    /// fire again (its reloading flag 0x80 cleared).
    fn clip_changed(&mut self) {
        self.changing = None;
        if self.weapon == self.launcher.slot() {
            let size = self.launcher.clip.max(1);
            if let Some(r) = self.launcher_rounds.as_mut()
                && let Some(full) = topped_up(*r, size)
            {
                *r = full;
            }
        } else if self.weapon == Weapon::Rifle
            && let Some(full) = topped_up(self.rifle_rounds, self.rifle.clip)
        {
            self.rifle_rounds = full;
        }
    }

    /// One frame of the emplaced gun she mans, its trigger `held` or not:
    /// as many rounds as its rate has come due.
    ///
    /// From the 360 code: a mounted weapon fires by the same shot loop as
    /// one in the hand (`Gun_ShotLoop` 0x82283A10), which waits 60 /
    /// `RateOfFire` a shot and carries what a frame came late into the
    /// next, so it keeps its rate at any frame rate
    /// ([`m2_engine::weapons::gun_shots`]). Until 2026-12-30 the port
    /// waited whole frames: 400 rounds a minute of the heavy machine gun's
    /// 450 at 60 fps, 180 of the grenade launcher's 200 at 30 fps.
    fn manned_step(&mut self, f: &mut Field<'_>, held: bool) {
        let Some(m) = &self.manned else { return };
        let first = self.mount_held[0] != Some((usize::MAX, m.entity as usize));
        if first && held {
            self.manned_run = None;
        }
        let (gap, rounds, auto) = (m.weapon.gap(), m.rounds, !m.weapon.semi);
        let shots = if held {
            m2_engine::weapons::gun_shots(&mut self.reload, gap, rounds, first, auto)
        } else {
            Vec::new()
        };
        for _ in &shots {
            self.manned_fire(f);
        }
        let fired = shots.len() as u32;
        if fired > 0 {
            let run = self.manned_run.get_or_insert((self.clock, 0, 0.0));
            run.1 += fired;
            run.2 = self.clock;
        }
        if (!held || fired == rounds)
            && let Some((from, n, last)) = self.manned_run.take()
            && n > 1
            && let Some(m) = &self.manned
        {
            eprintln!(
                "manned: {} fired {n} rounds in {:.2} s, {:.0} a minute (its record: {:.0}), {} left",
                m.weapon.name,
                last - from,
                60.0 * (n - 1) as f32 / (last - from).max(1e-3),
                m.weapon.rate_of_fire,
                m.rounds
            );
        }
    }

    /// Fires the emplaced gun she mans ([`Manned`]): a round of its
    /// weapon's from its barrel along the crosshair, held within its turn,
    /// as a vehicle's machine gun's rounds do (people, vehicles, crates
    /// and explosive props).
    fn manned_fire(&mut self, f: &mut Field<'_>) {
        let Some(m) = &mut self.manned else {
            return;
        };
        if m.rounds == 0 {
            return;
        }
        m.rounds -= 1;
        self.fired.manned += 1;
        let (gun, left) = (m.entity, m.rounds);
        let (_, dir) = Self::aim_ray(f.player);
        let aim = m.clamp(dir);
        let from = m.muzzle(aim);
        let w = &m.weapon;
        let feel = w.feel;
        let case = case_behind(f.arsenal, w.model, from, aim);
        let ammo = w.ammo;
        self.firing = ammo.template;
        let round = match ammo.key {
            Some(k) if k == m2_assets::name_hash("Bullet") => Round::Bullet,
            _ => Round::BulletLarge,
        };
        // A recoilless rifle's rocket, a howitzer's shell: as a vehicle's.
        match w.flight() {
            m2_engine::weapons::Flight::Round => {}
            m2_engine::weapons::Flight::Lobbed => {
                let goal = Self::aim_point(f.physics, f.people, f.player, None);
                // With the player's boost, as from her hands: the gun is
                // marked hers while she has its seat (0x8242E380).
                let speed = ammo.human_speed().max(1.0);
                let velocity = lob_round(from, goal, speed, ammo.gravity).unwrap_or(aim * speed);
                self.projectiles.push(Projectile::Round {
                    look: None,
                    at: from,
                    velocity,
                    flown: 0.0,
                    gravity: Some(ammo.gravity),
                    blast: ammo.burst(),
                });
                self.flash_fx(Some(feel), from, fx_turn(aim));
                self.sounds.push(Sound::Lob {
                    at: from,
                    set: feel.sound_set,
                });
                alarm(f.people, from);
                return;
            }
            _ => {
                self.projectiles.push(Projectile::Rocket {
                    at: from,
                    velocity: aim * ammo.human_speed().max(1.0),
                    flown: 0.0,
                    shell: false,
                    model: None,
                    owner: None,
                    fired_by: None,
                    blast: ammo.burst(),
                    direct: ammo.own_damage(true),
                    homing: None,
                    key: ammo.key,
                    army: false,
                    round: None,
                    gravity: ammo.gravity,
                    noise: ammo.noise,
                    wobble: None,
                    look: None,
                });
                if !self.flash_fx(Some(feel), from, fx_turn(aim)) {
                    self.effect(
                        Effect::Flash {
                            at: from,
                            dir: aim,
                            size: MG_FLASH,
                        },
                        FLASH_TIME,
                    );
                }
                self.sounds.push(Sound::Launch {
                    at: from,
                    set: feel.sound_set,
                });
                alarm(f.people, from);
                return;
            }
        }
        let reach = round_reach(from, aim);
        let hit = cast_shot(f.physics, f.people, from, aim, reach, None, None);
        let to = hit.map_or(from + aim * reach, |h| from + aim * h.0);
        let damage = ammo.damage_at(hit.map_or(reach, |h| h.0));
        let on_props = RIFLE_DAMAGE * damage / CARBINE_ROUND;
        if let Some((t, None)) = hit {
            self.round_on_vehicle(f, (from, aim, t), (damage, round), None);
            self.hit_explosives_in(f.explosives, from + aim * t, on_props);
            let key = self.strike_world(f.physics, from, aim, t);
            // What its rounds strike, now and then (PmcCon031: a gun
            // whose 300 rounds brought down no column).
            if left % 25 == 0 {
                eprintln!(
                    "manned: {:#x}'s round from {from:.1} strikes {:?} {t:.1} m on at {:.1}",
                    gun,
                    key,
                    from + aim * t
                );
            }
            self.struck.push(Strike {
                at: from + aim * t,
                damage: on_props,
                key,
                round: damage,
                kind: round_kind(ammo.key),
                hers: true,
            });
        }
        if let Some((d, Some(j))) = hit
            && self.round_on_person(
                f.people,
                j,
                (damage, ammo.hero),
                ammo.key,
                aim * SHOT_PUSH,
                Some(from + aim * d),
            )
        {
            self.remarks.push(Remark::Kill(f.people.victim_words(j)));
        }
        self.fired.rifle += 1;
        self.round_seen(&ammo, (from, to), true);
        self.gun_fired(
            Some(feel),
            (from, case),
            (aim, fx_turn(aim)),
            MG_FLASH,
            None,
        );
        alarm(f.people, from);
    }

    fn player_shoot(&mut self, f: &mut Field<'_>) {
        if self.rifle_rounds.clip == 0 {
            return;
        }
        self.rifle_rounds.clip -= 1;
        self.fired.rifle += 1;
        let (eye, aim) = Self::aim_ray(f.player);
        let (from, case) = Self::muzzle_and_case(f, f.arsenal.of_gun(&self.rifle));
        let ammo = self.rifle.ammo;
        self.firing = ammo.map_or(0, |a| a.template);
        let round = match ammo.and_then(|a| a.key) {
            Some(k) if k == m2_assets::name_hash("Bullet") || k == 0 => Round::Bullet,
            Some(_) => Round::BulletLarge,
            None => Round::Bullet,
        };
        // Each of its rounds a shot (the shotgun's 10), scattered over its
        // cone (degrees across: `ScatterMin`, more each shot held, to
        // `ScatterMax`; [`Feel::cone`]).
        // Each round anywhere in the round cone, evenly over it
        // ([`m2_engine::weapons::stray_in_cone`]). The aim assist turns
        // her camera, not the round ([`m2_engine::aim_assist`]).
        let feel = self.rifle.feel;
        let mut first = None;
        for _ in 0..self.rifle.pellets.max(1) {
            // Each round out of the cone as it stands, which it then
            // widens (0x822838B0).
            let cone = feel.cone(self.bloom.added);
            self.bloom.shot(&feel);
            let (a, b) = (self.random(), self.random());
            let dir = m2_engine::weapons::stray_360(aim, cone, feel.center_bias(), a, b);
            // Where the crosshair's line meets something: the round is
            // re-aimed from the muzzle through it and flies there at its
            // speed (the 360 has no hitscan: 0x82298208, 0x82297230).
            let reach = round_reach(eye, dir);
            let hit = cast_shot(f.physics, f.people, eye, dir, reach, None, None);
            let to = hit.map_or(eye + dir * reach, |h| eye + dir * h.0);
            first.get_or_insert(to);
            let way = (to - from).normalize_or(dir);
            self.projectiles.push(Projectile::Bullet {
                at: from,
                velocity: way * bullet_speed(ammo),
                flown: 0.0,
                shot: Shot {
                    ammo,
                    damage: self.rifle.damage,
                    firing: self.firing,
                    round,
                },
            });
        }
        let to = first.unwrap_or(eye + aim * round_reach(eye, aim));
        let feel = self.rifle.feel;
        let way = (to - from).normalize_or(aim);
        self.gun_fired(
            Some(feel),
            (from, case),
            (way, fx_turn(way)),
            RIFLE_FLASH,
            None,
        );
        if let Some((_, rig)) = &mut f.player.model {
            rig.fired();
        }
        alarm(f.people, f.player.character.position);
    }

    /// The vehicle she drives as homing weapons see it: where, how big,
    /// its template's `HomingTarget` signatures (none: not a target).
    fn her_mark(&self, f: &Field<'_>) -> Option<crate::homing::Mark<VehicleId>> {
        let v = &f.vehicles[f.player.driving?];
        let id = v.id?;
        let signature = if self.homing_check {
            [1.0, 1.0]
        } else {
            m2_engine::weapons::homing_signature(&self.homing_targets, &v.spec.label, v.spec.model)?
        };
        // The middle of its box, not its body's origin: that sits at the
        // wheels, and a seeker's line to it ran into the ground until the
        // holder was within a few metres (seen in the --homing-check run:
        // no lock from 40 m, one at 7 m).
        let (lo, hi) = v.spec.bounds;
        let place = f.physics.vehicle_transform(id)?;
        let at = place.transform_point3((lo + hi) * 0.5);
        Some(crate::homing::Mark {
            id,
            at,
            radius: (hi - lo).length() * 0.5,
            // Its box, as the 360's cone measures a target (0x822938C0).
            shape: Some((place, lo, hi)),
            signature,
        })
    }

    /// The warnings she hears go with her vehicle: another, or none,
    /// drops them; a frame passes for the rest.
    fn warn_for(&mut self, vehicle: Option<VehicleId>, dt: f32) {
        if vehicle != self.warned {
            self.warnings.drop_all();
            self.warned = vehicle;
        }
        self.warnings.tick(dt);
    }

    /// The homing missiles fired on her vehicle still flying: their
    /// rounds ([`crate::homing::ScriptSide`]), where they are and their
    /// heading (yaw, radians).
    pub fn rounds_flying(&self) -> Vec<(u32, Vec3, f32)> {
        self.projectiles
            .iter()
            .filter_map(|p| match p {
                Projectile::Rocket {
                    at,
                    velocity,
                    round: Some(r),
                    ..
                } => Some((*r, *at, velocity.x.atan2(velocity.z))),
                _ => None,
            })
            .collect()
    }

    /// Her TOW's wire, while her seat has one: along her crosshair's line
    /// (0x82295400: a player holder's camera position and facing), past
    /// her own vehicle.
    fn wire_hers(&mut self, f: &Field<'_>) {
        let Some(i) = f.player.driving else { return };
        let v = &f.vehicles[i];
        let Some((s, _)) = tow_of(v, self.seat) else {
            return;
        };
        let (eye, dir) = Self::aim_ray(f.player);
        let own = v.id;
        self.wires
            .entry((i, self.seat))
            .or_default()
            .aim(eye, dir, s.range, |o, d, r| {
                match own {
                    Some(id) => f.physics.cast_ray_past(o, d, r, id),
                    None => f.physics.cast_ray(o, d, r),
                }
                .map(|h| h.0)
            });
    }

    /// The warning cues to play (`false`) or stop (`true`) since last
    /// asked ([`crate::homing::Warnings`]).
    pub fn take_warning_cues(&mut self) -> Vec<(&'static str, bool)> {
        self.warnings.take_cues()
    }

    /// A soldier's homing launcher (360 0x822C95D8, 0x82294B70): while he
    /// has it up against her vehicle he names it as its target and its
    /// lock runs; a shot he asks for waits for the lock, then flies after
    /// her vehicle. A launcher that does not lock, or a target that is not
    /// her vehicle, fires as before.
    fn npc_seek(
        &mut self,
        f: &mut Field<'_>,
        i: usize,
        mark: Option<crate::homing::Mark<VehicleId>>,
        launches: bool,
        dt: f32,
    ) -> Seek {
        let n = &f.people.npcs[i];
        let Some(l) = n.launcher else {
            return Seek::Unguided;
        };
        let Some(s) = l.seeker.filter(|s| s.locks()) else {
            return Seek::Unguided;
        };
        let up = n.alive && n.weapon == Some(1) && n.foe_at.is_none();
        let from = n.chest() + Vec3::Y * 0.4;
        let physics = &*f.physics;
        let n = &mut f.people.npcs[i];
        if n.seeking.owner == 0 {
            self.lockers += 1;
            n.seeking.owner = self.lockers;
        }
        if up && mark.is_some() {
            n.seeking.named = crate::homing::NAMED;
        }
        let event = n.seeking.tick(dt, &s, from, mark, |o, d, r| {
            physics.cast_ray_vehicle(o, d, r, None).and_then(|h| h.1)
        });
        let locker = crate::homing::Locker::soldier(n.spawn, n.seeking.owner);
        if let Some(e) = event {
            self.warnings.hear(n.seeking.owner, e);
            self.scripts.post(e, locker);
        }
        if mark.is_none() || !up {
            return Seek::Unguided;
        }
        if launches {
            n.seeking.held = true;
        }
        if !n.seeking.held || n.seeking.lock.locked().is_none() {
            return Seek::Held;
        }
        n.seeking.held = false;
        let (events, target) = n.seeking.lock.launched();
        for (e, t) in events {
            if mark.map(|m| m.id) == Some(t) {
                self.warnings.hear(n.seeking.owner, e);
                self.scripts.post(e, locker);
            }
        }
        self.homing_fired += 1;
        eprintln!(
            "homing: a soldier's {:#x} locked on her vehicle fires",
            l.template
        );
        Seek::Fire(
            target
                .zip(l.ammo.homing)
                .map(|(t, h)| crate::homing::Homing::new(Guide::Vehicle(t), h)),
        )
    }

    /// A soldier's rocket from his launcher at her ([`crate::npc::Npc::launcher`]):
    /// from its fire node as he holds it ([`npc_launcher_muzzle`]), at its
    /// template's speed from a person's hands, bursting as its round says. He aims at his wandered aim
    /// point ([`AimWander`]) and the rocket strays within the launcher's
    /// own cone as every gun's round does (0x82283A10, 0x822838B0). A
    /// homing one is not locked on (invented: no lock is read for
    /// soldiers).
    fn npc_launch(
        &mut self,
        f: &mut Field<'_>,
        i: usize,
        target: Option<Vec3>,
        homing: Option<crate::homing::Homing<Guide>>,
    ) {
        let Some(aim) = target else { return };
        let n = &f.people.npcs[i];
        let Some(l) = n.launcher else { return };
        let from = npc_launcher_muzzle(f.arsenal, n, &l);
        let distance = from.distance(aim);
        let aimed = n.aim_wander.aim(from, aim);
        let feel = l.feel;
        let (a, b) = (self.random(), self.random());
        let dir = m2_engine::weapons::stray_360(
            (aimed - from).normalize_or(Vec3::Z),
            feel.cone(0.0),
            feel.center_bias(),
            a,
            b,
        );
        // Over his shoulder is the top of his own body's capsule: it
        // passes through him, as the 360's projectile skips its owner (the
        // `--homing-check` run: without that, each soldier's rocket killed
        // him).
        let fired_by = n.spawn;
        // At its `Velocity` alone: a soldier's gun has no player, so no
        // `HumanBoost` (0x82298208).
        let speed = Some(l.ammo.velocity)
            .filter(|&v| v > 0.0)
            .unwrap_or(ROCKET_SPEED);
        eprintln!(
            "rocket: a soldier fires his {:#x} at {distance:.0} m, from {:.2} m up, {:.2} m out",
            l.template,
            from.y - n.character.position.y,
            (from - n.character.position).with_y(0.0).length()
        );
        let round = if homing.is_some() {
            self.scripts.fired(l.ammo.template, from)
        } else {
            None
        };
        self.projectiles.push(Projectile::Rocket {
            at: from,
            velocity: dir * speed,
            flown: 0.0,
            shell: false,
            model: None,
            owner: None,
            fired_by,
            blast: l.ammo.burst(),
            direct: l.ammo.own_damage(false),
            homing,
            key: l.ammo.key,
            army: true,
            round,
            gravity: l.ammo.gravity,
            noise: l.ammo.noise,
            wobble: None,
            look: None,
        });
        if !self.flash_fx(Some(l.feel), from, fx_turn(dir)) {
            self.effect(
                Effect::Flash {
                    at: from,
                    dir,
                    size: RPG_FLASH,
                },
                FLASH_TIME * 1.6,
            );
        }
        self.sounds.push(Sound::Launch {
            at: from,
            set: l.feel.sound_set,
        });
    }

    /// A soldier's grenade thrown at `at` as the 360 throws one
    /// ([`soldier_lob`]), or as far as it goes that way.
    fn npc_throw(&mut self, f: &mut Field<'_>, i: usize, at: Vec3) {
        let feet = f.people.npcs[i].character.position;
        // The aim's spread: a way across and how far out (two draws of the
        // engine's generator, stream 1, 0x8215E110 and 0x8215E260).
        let turn = self.knock_rng.unit() * std::f32::consts::TAU;
        let r = self.knock_rng.unit();
        let spread = Vec3::new(turn.sin(), 0.0, turn.cos()) * (r * THROW_SPREAD);
        // His grenade falls as a thrown item does (0x82299110): the world's
        // pull and its template's `GravityScale`; he aims his lob with it.
        let scale = self
            .throwables
            .first()
            .and_then(Option::as_ref)
            .map_or(m2_engine::weapons::DEFAULT_GRAVITY_SCALE, |t| {
                t.gravity_scale
            });
        let gravity = m2_engine::physics::thrown_gravity(scale);
        let (from, velocity) = soldier_lob(feet, at, spread, gravity);
        eprintln!("{}", throw_line(from, at, velocity));
        // The grenade template's blast (inferred: the same `Grenade` as
        // hers); without one read, the alpha's own blast.
        let blast = self
            .throwables
            .first()
            .and_then(Option::as_ref)
            .and_then(|t| t.ammo.burst());
        self.projectiles.push(Projectile::Grenade {
            at: from,
            velocity,
            fuse: FUSE,
            blast,
            army: true,
            fall: gravity,
        });
    }

    /// A soldier's think at aiming, `dt` seconds: with a target, his aim
    /// wanders by his `Accuracy` and `Honorable` and how much she has her
    /// back to him ([`AimWander`]); his gun's cone settles as hers does
    /// ([`m2_engine::weapons::Bloom::settle`], the trigger held while he
    /// fires). How much she faces away counts only for her on foot: a
    /// soldier of another army, or her in a vehicle, is taken as side on
    /// (inferred: the 360 reads the target's own facing).
    fn npc_aim_step(&mut self, f: &mut Field<'_>, i: usize, target: Option<Vec3>, dt: f32) {
        let n = &f.people.npcs[i];
        if !n.alive {
            return;
        }
        if let Some(feel) = n.gun.and_then(|g| self.feels.get(&g.template).copied()) {
            let gap = n.gun.map_or(0.1, |g| 60.0 / g.rate_of_fire.max(1.0));
            let held = n.fires;
            f.people.npcs[i].bloom.settle(&feel, dt, gap, held, false);
        }
        let n = &f.people.npcs[i];
        let (Some(at), true) = (target, n.alert) else {
            return;
        };
        let away = if n.foe_at.is_none() && f.player.driving.is_none() {
            let line = (at - n.chest()).with_y(0.0).normalize_or_zero();
            let facing = f.player.facing;
            Vec3::new(facing.sin(), 0.0, facing.cos()).dot(line)
        } else {
            0.0
        };
        let (s, k) = AimWander::miss(n.accuracy(), n.ai.honorable, away);
        // His fire control keeps his target's place every 0.25 s for the
        // lead (0x822C95D8); a new target starts the watch afresh.
        let on_her = n.foe_at.is_none();
        let n = &mut f.people.npcs[i];
        if n.lead_on_her != on_her {
            n.lead = Default::default();
            n.lead_on_her = on_her;
        }
        n.lead.see(at, dt);
        let wander = &mut f.people.npcs[i].aim_wander;
        wander.step(s, k, dt, || {
            m2_engine::weapons::normal_pick(|| self.random())
        });
    }

    fn npc_shoot(&mut self, f: &mut Field<'_>, i: usize, target: Option<Vec3>, lead: bool) {
        let Some(aim) = target else { return };
        let n = &f.people.npcs[i];
        let gun = n.gun;
        let shooter = n.shooter;
        let at_her = n.foe_at.is_none();
        if !at_her {
            f.people.war_tally.0 += 1;
        }
        let (from, case) = match (f.arsenal.npc_gun(gun), f.people.kinds.get(n.kind)) {
            (Some(w), Some(_)) => {
                let (nodes, _) = n.rig.posed();
                f.arsenal
                    .in_hand(
                        w,
                        n.model_matrix(),
                        &nodes,
                        (n.hand, n.attach),
                        n.rig.two_handed,
                    )
                    .map_or((n.chest(), None), |m| {
                        (m.transform_point3(w.muzzle), w.eject.map(|e| e.placed(m)))
                    })
            }
            _ => (n.chest(), None),
        };
        // From the 360 code (0x822C95D8, 0x822D5620): he leads his target,
        // seen at his last look, by its watched velocity times his round's
        // time there, and aims up for his round's drop
        // ([`m2_engine::gunner_aim::aim`]); unseen, at where it is held.
        let aim = if lead {
            let n = &f.people.npcs[i];
            let seen = n.foe_at.is_some() || n.just_saw();
            let fall = gun.map_or(0.0, |g| g.fall);
            let v = n.lead.velocity;
            m2_engine::gunner_aim::aim(from, aim, v, v, seen, aim, army_speed(gun), fall)
        } else {
            aim
        };
        // From the 360 code: he aims at his wandered aim point
        // ([`AimWander`], 0x822BFD90), and each round (each of a
        // shotgun's pellets too) strays from that within his gun's cone
        // as it stands, which it then widens, as hers do (0x82283A10,
        // 0x822838B0). A gun whose template isn't read strays within
        // [`NPC_CONE`] (invented).
        let aimed = (n.aim_wander.aim(from, aim) - from).normalize_or(Vec3::Z);
        let pellets = gun.map_or(1, |g| g.pellets.max(1));
        let feel = gun.and_then(|g| self.feels.get(&g.template).copied());
        for k in 0..pellets {
            let (cone, bias) = match feel {
                Some(feel) => {
                    let b = &mut f.people.npcs[i].bloom;
                    let cone = feel.cone(b.added);
                    b.shot(&feel);
                    (cone, feel.center_bias())
                }
                None => (NPC_CONE, 1.0),
            };
            let (a, b) = (self.random(), self.random());
            let dir = m2_engine::weapons::stray_360(aimed, cone, bias, a, b);
            // From the 360 code: his round flies, as hers does, at its
            // speed (0x82298208); what it lands on takes what his hitscan
            // round's did ([`Combat::army_round_lands`]).
            self.projectiles.push(Projectile::Army {
                at: from,
                velocity: dir * army_speed(gun),
                flown: 0.0,
                round: ArmyRound {
                    from,
                    spawn: f.people.npcs[i].spawn,
                    shooter,
                    gun,
                    at_her,
                },
            });
            if k == 0 {
                f.people.heard_shot(i, from, ALERT_RANGE);
                // The shot as a stimulus, one for his weapon, and his
                // noise (`Bullet`, 1 s; inferred: soldiers' rifles fire
                // `Bullet` rounds).
                f.people.stimuli.shot(from, Some(shooter), shooter, None);
                f.people
                    .noise
                    .set(shooter, m2_engine::stimulus::NoiseClass::Bullet);
                self.gun_fired(
                    feel,
                    (from, case),
                    (dir, fx_turn(dir)),
                    RIFLE_FLASH,
                    Some(shooter),
                );
                f.people.npcs[i].rig.fired();
            }
        }
    }

    /// Says who shot her, from where, and what it took: the log named the
    /// round alone, not whose it was.
    fn log_round_on_her(&self, who: &str, from: Vec3, at: Vec3, lost: f32) {
        eprintln!(
            "hurt: a round {:08x} by {who} at {from:.1}, {:.0} m off, hits her at {at:.1}: \
             {lost:.1} lost, {:.1} left",
            self.firing,
            from.distance(at),
            self.hp
        );
    }

    /// A soldier's round that, flying `dir` from `at`, struck `hit` (metres
    /// along, and whom) or passed her (`her`: where), does what his
    /// hitscan round did there: an enemy of his struck is hurt by his
    /// gun's round and counted in the war's tally; she is hurt as by his
    /// gun; a vehicle struck takes it (and her in it, if it goes on into
    /// her car); the world struck wears as by her rounds.
    fn army_round_lands(
        &mut self,
        f: &mut Field<'_>,
        round: ArmyRound,
        (at, dir): (Vec3, Vec3),
        hit: Option<(f32, Option<usize>)>,
        her: Option<Vec3>,
    ) {
        let ArmyRound {
            from,
            spawn,
            shooter,
            gun,
            ..
        } = round;
        let i = spawn.and_then(|s| f.people.npcs.iter().position(|n| n.spawn == Some(s)));
        if let (Some((_, Some(j))), Some(i)) = (hit, i)
            && f.people.enemies(i, j)
        {
            // The round's `Damage` by their own row of the table, as
            // her rounds are, without her gun's `Hero` multiple.
            let round = gun.map_or(NPC_DAMAGE, |g| g.damage);
            let key = gun.and_then(|g| g.damage_key);
            let taken = round * self.on_person(&f.people.npcs[j], key);
            let killed = f.people.npcs[j].shot_by_army(taken, dir * SHOT_PUSH, shooter);
            f.people.war_tally.1 += 1;
            f.people.war_tally.2 += u32::from(killed);
        }
        if let Some(closest) = her {
            let damage = self.npc_round(gun);
            self.firing = gun.map_or(0, |g| g.template);
            let key = gun.and_then(|g| g.damage_key);
            self.hit_events.push(Hit {
                at: closest,
                round: self.firing,
                kind: key.unwrap_or(0),
                struck: Struck::Her,
                cell: Some(self.hero_scale(key)),
            });
            let lost = self.hurt_player(f, damage, Some(from));
            self.log_round_on_her(&format!("{shooter:#x}, on foot"), from, closest, lost);
            self.tally.taken_rounds += lost;
            self.tally.rounds_on_her += u32::from(lost > 0.0);
        }
        if let Some((t, None)) = hit {
            self.blame = Blame::NotHers;
            self.round_on_vehicle(f, (at, dir, t), npc_round_on_vehicle(gun), None);
            self.blame = Blame::Hers;
            if self.round_into_her_car(f, (at, dir, t), gun) {
                let damage = self.npc_round(gun);
                self.firing = gun.map_or(0, |g| g.template);
                let key = gun.and_then(|g| g.damage_key);
                self.hit_events.push(Hit {
                    at: at + dir * t,
                    round: self.firing,
                    kind: key.unwrap_or(0),
                    struck: Struck::Her,
                    cell: Some(self.hero_scale(key)),
                });
                let lost = self.hurt_player(f, damage, Some(from));
                self.tally.taken_rounds += lost;
                self.tally.rounds_on_her += u32::from(lost > 0.0);
                self.into_her_car += 1;
                eprintln!(
                    "combat: a round goes on into her car and hits her ({lost:.1} lost, {} so far)",
                    self.into_her_car
                );
            }
            // What of the world it meets, it wears as her rounds do.
            if let Some((_, _, Some(key))) = f.physics.cast_ray_keyed(at, dir, t + 0.05) {
                let round = gun.map_or(NPC_DAMAGE, |g| g.damage);
                self.struck.push(Strike {
                    at: at + dir * t,
                    damage: round,
                    key: Some(key),
                    round,
                    kind: round_kind(gun.and_then(|g| g.damage_key)),
                    hers: false,
                });
            }
        }
    }

    #[cfg(test)]
    fn npc_shoot_at_for_test(
        &mut self,
        physics: &mut Physics,
        player: &mut Player,
        people: &mut People,
        arsenal: &Arsenal,
        vehicles: &mut [ParkedVehicle],
        gun: Option<m2_engine::tuning::HandGun>,
    ) {
        self.soldier_shoots_her(physics, player, people, (arsenal, vehicles), gun, 5.0);
        let dt = 1.0 / 60.0;
        for _ in 0..600 {
            if !self.army_rounds_flying() {
                break;
            }
            let mut f = Field {
                physics: &mut *physics,
                player: &mut *player,
                people: &mut *people,
                vehicles: &mut *vehicles,
                arsenal,
                explosives: &mut [],
            };
            self.fly(&mut f, dt);
        }
    }

    #[cfg(test)]
    fn army_rounds_flying(&self) -> bool {
        self.projectiles
            .iter()
            .any(|p| matches!(p, Projectile::Army { .. }))
    }

    /// One shot of vehicle `i`'s main weapon of armed seat `seat`
    /// ([`armed_seats`]' index), for `--vehicle-round-check`: hers, or an
    /// AI gunner's at `goal`. Where the shell or rocket it fires is, and
    /// its velocity.
    pub(crate) fn seat_shot(
        &mut self,
        f: &mut Field<'_>,
        i: usize,
        seat: usize,
        goal: Option<Vec3>,
    ) -> Option<(Vec3, Vec3)> {
        self.projectiles.clear();
        if goal.is_some() {
            self.fire_mount(f, i, seat, 0, goal);
        } else {
            self.seat = seat;
            if !self.mounted_fire(f, i, 0) {
                self.vehicle_fire(f, i, false);
            }
        }
        self.heavy_rounds().next()
    }

    /// One tick of the crews' guns, for `--gunner-wander-check`: where the
    /// shells, rockets and lobbed rounds they fire leave from, and their
    /// velocity. None is left to fly on.
    pub(crate) fn crew_rounds(&mut self, f: &mut Field<'_>, dt: f32) -> Vec<(Vec3, Vec3)> {
        self.projectiles.clear();
        self.crews_fire(f, dt);
        self.heavy_rounds().collect()
    }

    /// The shells, rockets and lobbed rounds in flight: where, and their
    /// velocity.
    pub(crate) fn heavy_rounds(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.projectiles.iter().filter_map(|p| match *p {
            Projectile::Rocket { at, velocity, .. } | Projectile::Round { at, velocity, .. } => {
                Some((at, velocity))
            }
            _ => None,
        })
    }

    /// One pull of her gun `rifle`, for `--soldier-round-check`.
    pub(crate) fn her_shot(&mut self, f: &mut Field<'_>, rifle: Rifle) {
        self.rifle_rounds.clip = rifle.clip.max(1);
        self.rifle = rifle;
        self.player_shoot(f);
    }

    /// The rounds of guns in hand in flight: whether hers, where, and
    /// their velocity.
    pub(crate) fn rounds_in_flight(&self) -> impl Iterator<Item = (bool, Vec3, Vec3)> + '_ {
        self.projectiles.iter().filter_map(|p| match *p {
            Projectile::Bullet { at, velocity, .. } => Some((true, at, velocity)),
            Projectile::Army { at, velocity, .. } => Some((false, at, velocity)),
            _ => None,
        })
    }

    /// A soldier `away` metres in front of her fires once at her; his
    /// rounds are left in flight.
    pub(crate) fn soldier_shoots_her(
        &mut self,
        physics: &mut Physics,
        player: &mut Player,
        people: &mut People,
        (arsenal, vehicles): (&Arsenal, &mut [ParkedVehicle]),
        gun: Option<m2_engine::tuning::HandGun>,
        away: f32,
    ) {
        let target = self.target(player, true);
        people.npcs.clear();
        people.npcs.push(crate::npc::Npc::new(
            0,
            &crate::npc::empty_rig(),
            player.character.position + Vec3::new(0.0, 0.0, away),
            0.0,
            crate::npc::Brain::Post { facing: 0.0 },
            Some(1),
        ));
        people.npcs[0].gun = gun;
        let mut f = Field {
            physics,
            player,
            people,
            vehicles,
            arsenal,
            explosives: &mut [],
        };
        self.npc_shoot(&mut f, 0, target, true);
    }

    /// Whether a soldier's round that struck the vehicle she drives `t`
    /// along `dir` from `from` goes on into it and hits her, as the 360's
    /// hit does (`Hit_Apply` 0x8228BFA8, `Hit_IntoVehicle` 0x8228BD70): a
    /// round that goes into a vehicle of its row
    /// ([`m2_engine::weapons::goes_into_vehicle`]; a gun of no key fires a
    /// `Bullet`) is cast again from 2 m before the hit to 2 m after it, and
    /// who it meets there takes the same hit. Her body in the seat is the
    /// seated phantom's capsule ([`m2_engine::weapons::SeatedBody::READ`],
    /// from a Xenia runtime read) at her place, turned as her vehicle is
    /// (inferred).
    fn round_into_her_car(
        &self,
        f: &Field<'_>,
        (from, dir, t): (Vec3, Vec3, f32),
        gun: Option<m2_engine::tuning::HandGun>,
    ) -> bool {
        use m2_engine::weapons::{INTO_VEHICLE_REACH, goes_into_vehicle};
        let Some(v) = f.player.driving.and_then(|k| f.vehicles.get(k)) else {
            return false;
        };
        let (Some(id), Some(row)) = (v.id, v.spec.tuning.key) else {
            return false;
        };
        let round = gun
            .and_then(|g| g.damage_key)
            .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        if !goes_into_vehicle(round, row) {
            return false;
        }
        if !matches!(f.physics.cast_ray_vehicle(from, dir, t + 0.05, None), Some((_, Some(s))) if s == id)
        {
            return false;
        }
        let start = from + dir * (t - INTO_VEHICLE_REACH);
        let turn = f
            .physics
            .vehicle_transform(id)
            .map_or(Quat::IDENTITY, |m| m.to_scale_rotation_translation().1);
        let (a, seg, r) = m2_engine::weapons::SeatedBody::READ.at(Mat4::from_rotation_translation(
            turn,
            f.player.character.position,
        ));
        ray_capsule(start, dir, a, seg, r).is_some_and(|s| s <= 2.0 * INTO_VEHICLE_REACH)
    }

    /// Her round that struck an AI vehicle `t` along `dir` from `from`
    /// goes on into it and strikes a rider there, as the 360's hit does
    /// (`Hit_Apply` 0x8228BFA8, `Hit_IntoVehicle` 0x8228BD70): a round
    /// that goes into a vehicle of its row
    /// ([`m2_engine::weapons::goes_into_vehicle`]; a round of no key is a
    /// `Bullet`) is cast from 2 m before the hit to 2 m after it, and the
    /// first rider it meets takes the same hit: `damage` (its `Damage` at
    /// the distance, times her `HeroMultiplier`) times the damage table's
    /// `Human` cell for its key. A rider brought to 0 is killed and their
    /// seat empties. A rider's body is the seated phantom's capsule
    /// ([`m2_engine::weapons::SeatedBody`])
    /// in their seat clip's frame (inferred as the phantom's). Inferred:
    /// their row is `Human` (their template's own `ModifierKey` isn't read
    /// here).
    fn round_into_riders(
        &mut self,
        f: &mut Field<'_>,
        (from, dir, t): (Vec3, Vec3, f32),
        damage: f32,
        key: Option<u32>,
    ) {
        use m2_engine::weapons::{INTO_VEHICLE_REACH, goes_into_vehicle};
        let Some((_, Some(id))) = f.physics.cast_ray_vehicle(from, dir, t + 0.05, None) else {
            return;
        };
        let Some(i) = f.vehicles.iter().position(|v| v.id == Some(id)) else {
            return;
        };
        if Some(i) == f.player.driving {
            return;
        }
        let Some(row) = f.vehicles[i].spec.tuning.key else {
            return;
        };
        let round = key.unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        if !goes_into_vehicle(round, row) {
            return;
        }
        let start = from + dir * (t - INTO_VEHICLE_REACH);
        let struck = self
            .rider_spots
            .iter()
            .enumerate()
            .filter(|(_, r)| r.vehicle == i && r.hp > 0.0)
            .filter_map(|(k, r)| {
                let (a, seg, radius) = r.body.at(r.frame);
                let s = ray_capsule(start, dir, a, seg, radius)?;
                (s <= 2.0 * INTO_VEHICLE_REACH).then_some((k, s))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((k, _)) = struck else {
            return;
        };
        self.hurt_rider(k, damage, round, "goes on into vehicle");
    }

    /// Rider `rider_spots[k]` struck by her round of `DamageKey` `round`:
    /// `damage` times the damage table's `Human` cell for it (inferred:
    /// their row is `Human`); brought to 0, killed, and their seat
    /// empties ([`wear_rider`](Self::wear_rider)).
    fn hurt_rider(&mut self, k: usize, damage: f32, round: u32, how: &str) {
        self.hits += 1;
        let r = &self.rider_spots[k];
        let on = match r.prop {
            Some((gun, _)) => format!("strikes the gunner of emplaced gun {gun:#x}"),
            None => format!("{how} {} and hits its {:08x} rider", r.vehicle, r.seat),
        };
        self.wear_rider(k, damage, Some(round), &format!("her round {on}"));
    }

    /// Rider `rider_spots[k]` takes `damage` of `DamageKey` `key` (all of
    /// it without one) times the table's `Human` cell; brought to 0,
    /// killed. By her, unless [`Blame::NotHers`].
    fn wear_rider(&mut self, k: usize, damage: f32, key: Option<u32>, how: &str) {
        let cell = key
            .and_then(|key| {
                let table = self.damage_table.as_ref()?;
                table.scale(m2_assets::name_hash("Human"), key)
            })
            .unwrap_or(1.0);
        let r = &mut self.rider_spots[k];
        r.hp -= damage * cell;
        eprintln!("combat: {how} ({:.1} left)", r.hp.max(0.0));
        if r.hp > 0.0 {
            return;
        }
        let hers = self.blame != Blame::NotHers;
        match r.prop {
            Some((_, rider)) => self.gunner_kills.push((rider, hers)),
            None => self.rider_kills.push((r.vehicle, r.seat)),
        }
        if hers {
            self.tally.kills += 1;
            self.remarks.push(Remark::Kill(Vec::new()));
        }
    }

    /// A blast at `at`, `radius` metres out, reaches the gunners on
    /// emplaced guns as it does people on foot: found by its box search
    /// (0x82291B88) where their seated bodies are, hurt by `damage` at
    /// their middle's distance times the share of its rays that get
    /// through ([`m2_engine::blast_cover`]; without `rays` all of it within
    /// `radius`). Inferred: their own gun, which they stand up against,
    /// stops no ray. Vehicles' riders are not reached here (as before).
    fn blast_gunners(
        &mut self,
        physics: &Physics,
        (at, radius): (Vec3, f32),
        damage: impl Fn(f32) -> f32,
        reached: impl Fn(Vec3, u32) -> bool,
        (key, rays): (Option<u32>, Option<m2_engine::blast_cover::Rays>),
    ) {
        for k in 0..self.rider_spots.len() {
            let r = &self.rider_spots[k];
            let Some((gun, _)) = r.prop.filter(|_| r.hp > 0.0) else {
                continue;
            };
            let (a, way, thick) = r.body.at(r.frame);
            let feet = r.frame.transform_point3(Vec3::ZERO);
            let (b, middle) = (a + way, a + way * 0.5);
            let d = middle.distance(at);
            let lo = a.min(b) - Vec3::splat(thick);
            let hi = a.max(b) + Vec3::splat(thick);
            let found = match rays {
                Some(_) => m2_engine::blast_cover::found(at, radius, lo.min(feet), hi),
                None => d < radius,
            };
            if !found || !reached(feet, gun) {
                continue;
            }
            let ahead = r.frame.transform_vector3(Vec3::Z);
            let share = rays.map_or(1.0, |mode| {
                let clear: Vec<bool> =
                    m2_engine::blast_cover::rays(mode, at, feet, ahead.x.atan2(ahead.z))
                        .into_iter()
                        .map(|(from, to)| way_clear(physics, from, to, Some(gun)))
                        .collect();
                m2_engine::blast_cover::share(mode, &clear)
            });
            let hurt = damage(d) * share;
            if hurt > 0.0 {
                let how = format!("a blast {d:.1} m off hits the gunner of emplaced gun {gun:#x}");
                self.wear_rider(k, hurt, key, &how);
            }
        }
    }

    /// Vehicles running into her on foot, as the 360's proxy contacts do
    /// ([`m2_engine::run_over`]): each update a vehicle's hull touches her,
    /// the touch makes a collision event (0x82178AD8) and the crash step
    /// (0x8228B5F0, 0x82287CF8) hurts her by a hundredth of its size times
    /// her damage table cell (`Hero`'s for the vehicle's `Car`), only
    /// when the vehicle moves at 1 m/s or more and closes on her at 6 m/s
    /// or more, and only past 1.
    ///
    /// **Inferred**: her proxy's contact with the vehicle is her capsule
    /// within its hull (padded as a person's is, [`crate::npc::in_ram`]);
    /// the contact point is the nearest point of the hull's box to her
    /// middle and the normal points from it to her, level; her mass (proxy
    /// +0x70) is `_HumanPhysics` `Mass` ([`BODY_MASS`]). Each game step is
    /// one contact update.
    pub fn vehicles_hit_her(&mut self, f: &mut Field<'_>, _dt: f32) {
        // Only on foot: seated, her own vehicle's hull holds her (playtest
        // 5: driving hurt her once a second, 22 times in one drive).
        if f.player.driving.is_some() {
            return;
        }
        let hero = m2_assets::name_hash("Hero");
        let kind = m2_assets::name_hash(m2_engine::durability::RAM_KIND);
        let cell = self
            .damage_table
            .as_ref()
            .and_then(|t| t.scale(hero, kind))
            .unwrap_or(1.0);
        let her = f.player.character.position + Vec3::Y * 0.9;
        let her_velocity = f.player.character.velocity;
        let mut hits = Vec::new();
        for v in f.vehicles.iter() {
            let Some(id) = v.id else { continue };
            let Some(at) = f.physics.vehicle_transform(id) else {
                continue;
            };
            let (lo, hi) = v.spec.hull;
            let feet = at.inverse().transform_point3(f.player.character.position);
            let local = at.inverse().transform_point3(her);
            if !crate::npc::in_ram(feet, crate::npc::capsule(&f.player.motion), (lo, hi)) {
                continue;
            }
            let inside = local.cmpge(lo).all() && local.cmple(hi).all();
            let point = at.transform_point3(local.clamp(lo, hi));
            let normal = (her - point).with_y(0.0);
            let normal = if normal.length_squared() > 1e-6 {
                normal.normalize()
            } else {
                (her - at.transform_point3((lo + hi) * 0.5))
                    .with_y(0.0)
                    .normalize_or(Vec3::X)
            };
            let origin = at.transform_point3(Vec3::ZERO);
            let velocity = f.physics.vehicle_velocity(id);
            let spin = f.physics.vehicle_spin(id);
            let touch = m2_engine::run_over::Touch {
                person_mass: BODY_MASS,
                person_velocity: her_velocity,
                body_mass: v.spec.mass,
                body_velocity: velocity + spin.cross(point - origin),
                normal,
            };
            let Some(event) = touch.event() else { continue };
            let damage = m2_engine::run_over::person_damage(&event, velocity.length(), cell);
            eprintln!(
                "run over: contact: closing {:.2} m/s, size {:.1}, vehicle {:.2} m/s, damage {damage:.2}, her middle {} the hull, {:.2} m along it",
                event.closing,
                event.size,
                velocity.length(),
                if inside { "inside" } else { "outside" },
                local.z
            );
            if damage > 0.0 {
                hits.push((damage, point));
            }
        }
        hits.append(&mut self.bumps_her);
        for (damage, from) in hits {
            let lost = self.hurt_player(f, damage, Some(from));
            self.run_overs.0 += 1;
            self.run_overs.1 += lost;
            eprintln!("run over: a vehicle ran into her for {damage:.1} ({lost:.1} health lost)");
            // No knockdown for her: the 360's knockdown on a vehicle's hit
            // (0x82422480) is for those without a player record (0x8222C3E8
            // on 0x83657FA8), and the stagger picker gives a player none
            // for a direct hit that is not a melee bash (0x824220B0).
        }
    }

    /// Her collision event with a moving prop of `DamageKey` `kind` moving
    /// at `prop_speed` ([`crate::game`]'s person bumps, 0x82178AD8): what
    /// the crash step does to her (0x8228B5F0, 0x82287CF8,
    /// [`m2_engine::run_over::person_damage`] by her `Hero` row's cell),
    /// taken with the vehicles' hits ([`vehicles_hit_her`](Self::vehicles_hit_her)).
    pub fn bumped_her(
        &mut self,
        event: m2_engine::run_over::Event,
        prop_speed: f32,
        kind: u32,
        at: Vec3,
    ) {
        let hero = m2_assets::name_hash("Hero");
        let cell = self
            .damage_table
            .as_ref()
            .and_then(|t| t.scale(hero, kind))
            .unwrap_or(1.0);
        let damage = m2_engine::run_over::person_damage(&event, prop_speed, cell);
        if damage > 0.0 {
            self.bumps_her.push((damage, at));
        }
    }

    /// Person `j`'s collision event with a moving prop of `DamageKey`
    /// `kind`: the crash step's damage to them
    /// ([`m2_engine::run_over::person_damage`] by their row's cell,
    /// [`on_person`](Self::on_person)). `others`: another's strike threw it
    /// ([`Self::threw`]). True if it killed them.
    pub fn bumped_person(
        &mut self,
        people: &mut People,
        j: usize,
        (event, prop_speed): (m2_engine::run_over::Event, f32),
        kind: u32,
        at: Vec3,
        others: bool,
    ) -> bool {
        let Some(n) = people.npcs.get(j) else {
            return false;
        };
        let cell = self.on_person(n, Some(kind));
        let damage = m2_engine::run_over::person_damage(&event, prop_speed, cell);
        if damage <= 0.0 {
            return false;
        }
        let n = &mut people.npcs[j];
        let push = (n.character.position - at).with_y(0.0);
        eprintln!("bump: a prop hit person {j} for {damage:.1}");
        // Who set it moving is not kept, but that another's strike did:
        // nobody's casualty.
        n.how = crate::npc::How::Prop;
        let was = n.account();
        let killed = n.hurt(damage, push);
        if others {
            n.not_hers(was);
        } else {
            n.casualty_not_hers(was);
        }
        killed
    }

    /// Knocks her down for `seconds` (0x82423848's time down): the state
    /// table's `KnockDown` and `KnockedDown` `Idle` are of the mode `FULL`,
    /// so she goes limp where she stands and lies, her controls dropped,
    /// until [`KnockedHer::stands`]. Not while down already, nor seated.
    pub fn knock_her_down(&mut self, f: &mut Field<'_>, seconds: f32) {
        if f.player.down || f.player.driving.is_some() || f.player.seated || self.hp <= 0.0 {
            return;
        }
        let body = f.player.model_matrix();
        let Some((_, rig)) = &mut f.player.model else {
            return;
        };
        rig.animator.set_upper(None);
        rig.two_handed = false;
        let (nodes, _) = rig.posed();
        let world: Vec<Mat4> = nodes.iter().map(|m| body * *m).collect();
        let id = f.physics.add_ragdoll_named(
            &rig.skeleton.name_hashes,
            &rig.skeleton.parents,
            &world,
            Some(&rig.skeleton.inverse_bind),
            f.player
                .launch
                .take()
                .unwrap_or(f.player.character.velocity),
        );
        // Alive, she goes down with her joint motors on (0x82421E98).
        f.physics.power_ragdoll(id, true);
        f.player.ragdoll = Some(id);
        f.player.down = true;
        f.player.aiming = false;
        f.player.firing = false;
        let entering = KNOCKDOWN_ENTER;
        eprintln!("knockdown: she is down for {seconds:.1} s, after a {entering:.2} s KnockDown");
        self.knocked = Some(KnockedHer {
            seconds,
            entering,
            ..KnockedHer::default()
        });
    }

    /// A step of her knockdown: counting her time down and how her limp
    /// body lies; up when [`KnockedHer::stands`], where the body lay,
    /// facing along it.
    fn knocked_step(&mut self, f: &mut Field<'_>, dt: f32) {
        if let Some(seconds) = f.player.knock_for.take() {
            self.knock_her_down(f, seconds);
        }
        if f.player.tossed {
            f.player.tossed = false;
            let r = self.knock_rng.unit();
            let seconds =
                m2_engine::melee::knockdown_seconds(self.toss_getup, HER_PLAYER_RECORD, r);
            self.knock_her_down(f, seconds);
        }
        // Crawled out of an overturned vehicle: at the slide's end
        // 0x8239EDA8 posts `Stand`, which the human state table leads from
        // `Prone` `CrawlExitVehicle` to its `Getup`, and that one's
        // `Complete` to `Upright` `Idle`. Her controls are held until then
        // (inferred, as for any getting up).
        if std::mem::take(&mut f.player.crawled_out) && self.knocked.is_none() {
            let clip = f.player.moves.crawl_out[1];
            let seconds = f.player.model.as_mut().and_then(|(_, rig)| {
                let c = clip?;
                let action = m2_assets::name_hash("CrawlExitVehicleGetup");
                rig.animator.play_action(c, true, action);
                Some(rig.clips[c].clip.header.duration)
            });
            eprintln!("crawl: she gets up ({:.2} s clip)", seconds.unwrap_or(0.0));
            if let Some(s) = seconds.filter(|&s| s > 0.0) {
                f.player.down = true;
                f.player.aiming = false;
                f.player.firing = false;
                self.knocked = Some(KnockedHer {
                    rising: Some(s),
                    ..KnockedHer::default()
                });
            }
        }
        let Some(k) = &mut self.knocked else {
            return;
        };
        // Getting up: her controls back as the clip ends.
        if let Some(left) = &mut k.rising {
            *left -= dt;
            if *left <= 0.0 {
                self.knocked = None;
                f.player.down = false;
                eprintln!("knockdown: she is up");
            }
            return;
        }
        let Some(id) = f.player.ragdoll else {
            self.knocked = None;
            return;
        };
        k.step(crate::npc::limp_root(f.physics, id), dt);
        if !k.stands() {
            return;
        }
        let nodes = f.physics.ragdoll_nodes(id);
        if let Some(at) = nodes.as_deref().and_then(crate::npc::limp_middle) {
            let from = at + Vec3::Y;
            let y = f
                .physics
                .cast_ray(from, -Vec3::Y, 6.0)
                .map_or(f.player.character.position.y, |(d, _)| from.y - d + 0.05);
            f.player.character.position = Vec3::new(at.x, y, at.z);
            f.player.character.velocity = Vec3::ZERO;
        }
        if let (Some(n), Some((_, rig))) = (nodes.as_deref(), &f.player.model)
            && let Some(yaw) = crate::npc::getup_yaw(n, &rig.skeleton.name_hashes)
        {
            f.player.facing = yaw;
        }
        f.physics.remove_ragdoll(id);
        f.player.ragdoll = None;
        // `Stand` leads to `KnockedDown` `Getup`, an action with a clip
        // (mode `NONE`): her rig's get-up clip, snapped into, her controls
        // held until it ends; without one she is up at once.
        let clip = f.player.model.as_mut().and_then(|(_, rig)| {
            let c = crate::npc::FightClips::find(rig).getup?;
            rig.animator
                .play_action(c, true, m2_engine::blend::action::GETUP);
            Some(rig.clips[c].clip.header.duration)
        });
        eprintln!("knockdown: she gets up ({:.2} s clip)", clip.unwrap_or(0.0));
        match clip {
            Some(seconds) if seconds > 0.0 => {
                if let Some(k) = &mut self.knocked {
                    k.rising = Some(seconds);
                }
            }
            _ => {
                self.knocked = None;
                f.player.down = false;
            }
        }
    }

    /// The vehicle she is in was wrecked: the 360's death exit. She is put
    /// out at her seat (else at a clear point), not hurt by it, and her
    /// ragdoll goes live with a level launch away from the vehicle; she is
    /// down [`crate::game::DEATH_EXIT_DOWN`] s, then gets up as from any
    /// knockdown ([`Combat::knock_her_down`]).
    ///
    /// From the 360 code: the vehicle's death (0x82205BE0) posts each
    /// rider the seat message kind 4 (queue 0x831C2498), mode 3 (2 if the
    /// vehicle's flags have 0x10000000; then its ordinary exit choice, not
    /// ported). The rider system (0x82299918 -> 0x822A55D0 -> 0x822A0F58)
    /// takes exit 4 for mode 3 (0x822A2B60), 0x822A2178: a state change
    /// 0xBFFCEEA0 to her, her time down 0x82423848(3.0), and, when her way
    /// out is clear (0x8229AC90 false), her placed at the seat's own
    /// transform (0x823F8370 -> 0x823F8178), else put out at a clear point
    /// (0x822A13D0); no velocity. The ragdoll controller takes the same
    /// message with byte +0x21 = 3 and launches her 10 m/s level away from
    /// what the seat is attached to (0x82428EA0; that lookup 0x82156978 on
    /// 0x83653DF8 gives the vehicle is inferred). Her limbs meet the wreck
    /// as it is thrown up under her (the ragdoll's collision layer against
    /// vehicles is not read: inferred). No damage reaches her (Xenia: 100
    /// -> 100).
    fn her_vehicle_wrecked(&mut self, f: &mut Field<'_>) {
        let Some(i) = f.player.driving else {
            return;
        };
        let Some(v) = f.vehicles.get(i).filter(|v| v.wrecked) else {
            return;
        };
        let label = v.spec.label.clone();
        let Some(vehicle) = crate::game::death_exit(f.physics, v, f.player) else {
            return;
        };
        self.seat = 0;
        self.rider_of = Some(i);
        let out = f.player.character.position;
        let launch = crate::game::death_launch(vehicle, out);
        f.player.launch = Some(launch);
        f.player.knock_for = Some(crate::game::DEATH_EXIT_DOWN);
        self.death_exit = Some(DeathExit {
            vehicle,
            out,
            launch,
            hp: self.hp,
            hp_up: self.hp,
            ..DeathExit::default()
        });
        eprintln!(
            "wreck: death exit out of the {label} at {out:.2}, launch {launch:.2} ({:.2} m/s level); health {:.1}",
            launch.with_y(0.0).length(),
            self.hp
        );
    }

    /// Watches her death exit ([`DeathExit`]) until she is up: when her
    /// ragdoll went live, how high and how far its root went, when she
    /// stood; 10 s at most.
    fn her_death_exit(&mut self, f: &Field<'_>, dt: f32) {
        let Some(d) = &mut self.death_exit else {
            return;
        };
        d.t += dt;
        if let Some(id) = f.player.ragdoll {
            d.live_at.get_or_insert(d.t);
            if let Some(root) = crate::npc::limp_root(f.physics, id) {
                let rise = root.y - d.out.y;
                if rise > d.peak {
                    d.peak = rise;
                    d.peak_at = d.t;
                }
                d.lay = root.with_y(0.0).distance(d.vehicle.with_y(0.0));
            }
        }
        let up = d.live_at.is_some() && !f.player.down;
        if !up && d.t < 10.0 {
            return;
        }
        if up {
            d.up_at = Some(d.t);
        }
        d.hp_up = self.hp;
        eprintln!(
            "wreck: death exit: ragdoll live {}, peak +{:.2} m at {:.2} s, {:.2} m out, up {}; health {:.1} -> {:.1}",
            d.live_at
                .map_or("never".to_owned(), |t| format!("at {t:.3} s")),
            d.peak,
            d.peak_at,
            d.lay,
            d.up_at
                .map_or("not in 10 s".to_owned(), |t| format!("at {t:.2} s")),
            d.hp,
            d.hp_up
        );
        self.death_exit_done = self.death_exit.take();
        self.rider_of = None;
    }

    /// Takes all of vehicle `i`'s health through the vehicles' own damage
    /// ([`Combat::hurt_vehicle`]): for `--wreck-rider-check`.
    pub fn kill_vehicle(&mut self, physics: &mut Physics, v: &mut ParkedVehicle, i: usize) {
        let all = v.most_health() * 2.0 + 1.0;
        self.hurt_vehicle(physics, v, i, all);
    }

    /// A blast at `at` of `DamageKey` `key` reached her: alive after it,
    /// she staggers as the 360 has area damage do
    /// ([`m2_engine::stagger`]: the long stagger, for the explosion keys
    /// only), by the `way` the hit came ([`blast_reach`]).
    fn blast_staggers_her(&self, f: &mut Field<'_>, way: Vec3, key: Option<u32>) {
        f.player.stagger(
            &m2_engine::stagger::Event {
                direction: way.with_y(0.0),
                direct: false,
                melee: false,
                key,
            },
            self.untouchable(),
        );
    }

    /// The motion blur's velocity multiplier after `dt` more seconds, as
    /// the 360's per-player update has it (0x82439B98): in survival mode
    /// the beat ([`survival_beat`]) takes it to five times the beat (at
    /// most 5) when that is above [`MOTION_BLUR`]; out of it the blur is
    /// [`MOTION_BLUR`], and a beat under way runs on until a tenth of it
    /// is under 0.01, then starts from nothing next time.
    fn survival_blur(&mut self, dt: f32) -> f32 {
        let mut beat = || {
            self.beat += dt;
            survival_beat(self.beat).unwrap_or_else(|| {
                self.beat = 0.0;
                0.0
            })
        };
        if self.survival && self.survival_beat {
            let b = beat();
            self.beat_left = (-0.1 * b).clamp(-0.1, 0.01);
            (5.0 * b).clamp(MOTION_BLUR, 5.0)
        } else if self.survival {
            // In survival mode without the beat (+0x188 clear), 0x82439B98
            // leaves the blur as it is.
            MOTION_BLUR
        } else {
            if self.beat_left != 0.0 {
                let b = beat();
                let left = (-0.1 * b).clamp(-0.1, 0.01);
                if left.abs() < 0.01 {
                    self.beat = 0.0;
                    self.beat_left = 0.0;
                } else {
                    self.beat_left = left;
                }
            }
            MOTION_BLUR
        }
    }

    /// Where the health clamp stops her health ([`CLAMP_FLOOR`]).
    fn clamp_floor(&self) -> f32 {
        if self.coop {
            CLAMP_FLOOR_COOP
        } else {
            CLAMP_FLOOR
        }
    }

    /// The damage a hit does her, as the 360's health change has it
    /// (0x822889F8): with the clamp on, a hit that would leave her under
    /// the floor turns her survival mode on (0x8243AED8(player, 1, 1));
    /// with it off, survival mode cuts a hit someone dealt
    /// (`attacked`) to [`SURVIVAL_DAMAGE`]. The floor itself is applied
    /// by the caller. A hit from a crusher (`crushed`: its template
    /// carries `Crusher`, table 0x83655CC8, [`m2_game::crusher`]) is
    /// neither held by the clamp nor starts survival mode.
    /// One step of `dt` of her healing without the scripts ([`REGEN_AFTER`]);
    /// `seated`: she sits in a vehicle.
    fn heal(&mut self, seated: bool, dt: f32) {
        let after = if self.survival {
            REGEN_AFTER_SURVIVAL
        } else {
            REGEN_AFTER
        };
        if self.quiet < after {
            self.heal_wait = 0.0;
            return;
        }
        self.heal_wait -= dt;
        let missing = self.max_hp - self.hp;
        if self.heal_wait > 0.0 || missing <= 0.0 {
            return;
        }
        let amount = missing * HEAL_SHARE * if seated { 2.0 } else { 1.0 };
        self.hp = (self.hp + amount.max(1.0)).min(self.max_hp);
        self.heal_wait = (HEAL_PACE / amount).max(HEAL_SOONEST);
    }

    /// Whether scripts of either host hold her invincible: from the 360
    /// code, any reason that holds is enough and she takes nothing
    /// (`DamageFlags_IsInvincible` 0x8228CA80, `Damage_ApplyToHealth`
    /// 0x822889F8).
    pub fn untouchable(&self) -> bool {
        self.invincible || self.hijack_invincible
    }

    fn survival_damage(&mut self, damage: f32, attacked: bool, crushed: bool) -> f32 {
        if self.health_clamp && !crushed {
            if self.hp - damage < self.clamp_floor() && !self.survival {
                eprintln!("combat: survival mode on (the clamp caught a hit)");
                self.survival = true;
                self.survival_beat = true;
            }
            damage
        } else if self.survival && attacked {
            damage * SURVIVAL_DAMAGE
        } else {
            damage
        }
    }

    /// Whether her seat keeps her from every hit but a crusher's: she
    /// rides, and the seat is not `bIsPlayerVulnerable`
    /// ([`m2_engine::seats::shields_player`], from the 360 code).
    fn seat_shields_her(&self, f: &Field<'_>) -> bool {
        f.player.driving.is_some() && !self.her_seat_vulnerable
    }

    /// `damage` done to her from `from`: the health she lost.
    fn hurt_player(&mut self, f: &mut Field<'_>, damage: f32, from: Option<Vec3>) -> f32 {
        self.hurt_player_as(f, damage, from, false)
    }

    /// The damage table's cell for a person struck by a loose piece: the
    /// `Human` row (a key the table lacks finds its first row, 0x82398890)
    /// and the first column, as the pieces' own `DamageKey` is not read
    /// yet (inferred: debris templates name none).
    fn human_crush_cell(&self) -> f32 {
        let Some(t) = self.damage_table.as_ref() else {
            return 1.0;
        };
        let (rows, columns) = t.keys();
        let human = m2_assets::name_hash("Human");
        let row = rows.iter().position(|&k| k == human).unwrap_or(0);
        let (Some(&r), Some(&c)) = (rows.get(row), columns.first()) else {
            return 1.0;
        };
        t.scale(r, c).unwrap_or(1.0)
    }

    /// Loose pieces coming down on the limp, as the 360's collision damage
    /// has it ([`m2_engine::crush`]; 0x8228B5F0, 0x82287CF8): each new
    /// contact of a piece with a ragdoll's bone, its size from the bone's
    /// and the piece's masses, the piece's `Crusher` modifier standing
    /// when it comes down onto the body; damage by the `Human` row. A
    /// crusher's hit on her goes past her health clamp
    /// ([`Combat::hurt_player_crushed`]); people take theirs with no
    /// attacker of hers. A living person's body is a shape phantom on the
    /// 360 (0x82176F38, +0x2B4) and has no such contacts. Returns each
    /// hit: (the person, `None` for her; the damage; whether a crusher).
    ///
    /// `crusher_of` answers for a piece not yet in
    /// [`debris_crushers`](Self::debris_crushers): a broken-apart or
    /// knocked-loose prop's piece, by the template it goes as
    /// (`Props::sent_off_as`); its answer is kept.
    pub fn limp_crushes(
        &mut self,
        f: &mut Field<'_>,
        crusher_of: impl Fn(m2_engine::DebrisId) -> Option<f32>,
    ) -> Vec<(Option<usize>, f32, bool)> {
        let cell = self.human_crush_cell();
        let mut out = Vec::new();
        for i in 0..f.people.npcs.len() {
            let Some(id) = f.people.npcs[i].ragdoll else {
                continue;
            };
            for (damage, crushed, _) in self.crush_hits(f.physics, id, &crusher_of, cell) {
                let n = &mut f.people.npcs[i];
                if n.alive {
                    n.hurt_by_nobody(damage);
                }
                out.push((Some(i), damage, crushed));
            }
        }
        if let Some(id) = f.player.ragdoll {
            for (damage, crushed, h) in self.crush_hits(f.physics, id, &crusher_of, cell) {
                let from = f.player.character.position + h.normal;
                if crushed {
                    self.hurt_player_crushed(f, damage, from);
                } else {
                    self.hurt_player(f, damage, Some(from));
                }
                out.push((None, damage, crushed));
            }
        }
        out
    }

    /// The new hits of loose pieces on ragdoll `id`
    /// ([`Physics::ragdoll_debris_hits`]) that do damage: (damage, whether
    /// a crusher's, the hit). A piece's modifier is looked up once.
    fn crush_hits(
        &mut self,
        physics: &mut Physics,
        id: m2_engine::RagdollId,
        crusher_of: &impl Fn(m2_engine::DebrisId) -> Option<f32>,
        cell: f32,
    ) -> Vec<(f32, bool, m2_engine::physics::DebrisHit)> {
        physics
            .ragdoll_debris_hits(id)
            .into_iter()
            .filter_map(|h| {
                let m = *self
                    .debris_crushers
                    .entry(h.debris)
                    .or_insert_with(|| crusher_of(h.debris).unwrap_or(1.0));
                let c = m2_engine::crush::crush_hit(&h, m)?;
                let damage = m2_engine::crush::crush_damage(&c, cell);
                (damage > 0.0).then_some((damage, c.crusher.is_some(), h))
            })
            .collect()
    }

    /// Hurts her by a crusher's hit (falling debris whose template carries
    /// `Crusher`): from the 360 code (0x822889F8), past the health clamp
    /// and without starting survival mode ([`Combat::limp_crushes`]).
    pub fn hurt_player_crushed(&mut self, f: &mut Field<'_>, damage: f32, from: Vec3) -> f32 {
        self.hurt_player_as(f, damage, Some(from), true)
    }

    fn hurt_player_as(
        &mut self,
        f: &mut Field<'_>,
        damage: f32,
        from: Option<Vec3>,
        crushed: bool,
    ) -> f32 {
        if self.down > 0.0 || self.untouchable() {
            return 0.0;
        }
        // Riding, only a crusher or a `bIsPlayerVulnerable` seat lets a hit
        // through (0x822889F8).
        if !crushed && self.seat_shields_her(f) {
            return 0.0;
        }
        let damage = self.survival_damage(damage, from.is_some(), crushed);
        // Kept for the HUD; only the latest if nothing reads them.
        if self.hurts.len() >= MAX_HURTS {
            self.hurts.remove(0);
        }
        self.hurts.push((damage, from));
        self.quiet = 0.0;
        let clamp = self.health_clamp && !crushed;
        let floor = if self.unkillable_her {
            crate::npc::UNKILLABLE_FLOOR.max(if clamp { self.clamp_floor() } else { 0.0 })
        } else if clamp {
            self.clamp_floor()
        } else {
            0.0
        };
        let before = self.hp;
        self.hp = (self.hp - damage).max(floor.min(self.hp));
        let lost = (before - self.hp).max(0.0);
        if self.hp < crate::death::DEATH_BELOW {
            self.tally.downs += 1;
            self.remarks.push(Remark::Down);
            // With the scripts running she stays down for their death
            // flow ([`crate::death`]); without, the alpha's own stand-up.
            self.down = crate::death::down_time(self.scripted_health);
            self.died = self.scripted_health;
            // Only a revive from now on stands her up.
            self.revive_hp = None;
            f.player.down = true;
            f.player.aiming = false;
            f.player.firing = false;
            // On foot the 360 posts her `Die` (0x82287F98, when no hit's
            // direction is picked), whose action has no clip and the mode
            // `FULL`: she goes limp where she stands. The beta does not
            // record where a hit landed on her, so it is always the plain
            // death; the clip played here before (479c4a51) is `Upright`
            // `ProneTransition`'s by the tables, not a death. In a
            // vehicle the same `Die` goes, by the state table, to
            // `InVehicle` `Die` (ragdoll mode `NONE`), then `Dead`: she
            // stays in the seat, animated, playing the seat's own clips
            // ([`crate::hijack::seated_death`]).
            // Knocked down, she lies limp already: the same body dies.
            self.knocked = None;
            let on_foot =
                f.player.driving.is_none() && !f.player.seated && f.player.ragdoll.is_none();
            let body = f.player.model_matrix();
            if let Some((_, rig)) = &mut f.player.model {
                rig.animator.set_upper(None);
                rig.two_handed = false;
                if on_foot {
                    let (nodes, _) = rig.posed();
                    let world: Vec<Mat4> = nodes.iter().map(|m| body * *m).collect();
                    // Limp from rest: what shove the 360 gives the body
                    // was not traced.
                    let id = f.physics.add_ragdoll_named(
                        &rig.skeleton.name_hashes,
                        &rig.skeleton.parents,
                        &world,
                        Some(&rig.skeleton.inverse_bind),
                        Vec3::ZERO,
                    );
                    f.player.ragdoll = Some(id);
                }
            }
            f.people.stand_down();
        } else {
            self.remarks.push(Remark::Hurt);
        }
        lost
    }

    /// Takes a round from the launcher's clip, loading the next clip from
    /// the stored rounds once it is spent: false with none to fire.
    /// Whether her launcher has nothing left to fire, loaded or stored
    /// (or she carries none).
    pub fn launcher_empty(&self) -> bool {
        self.launcher_rounds
            .as_ref()
            .is_none_or(|r| r.clip == 0 && r.stored == 0)
    }

    fn spend_launcher_round(&mut self) -> bool {
        let Some(rounds) = self.launcher_rounds.as_mut() else {
            return false;
        };
        // Spent, its clip is changed as the rifle's is ([`Self::change_clip`]).
        if rounds.clip == 0 {
            return false;
        }
        rounds.clip -= 1;
        self.reload = self.launcher.gap;
        true
    }

    /// A homing launcher locks on the vehicle the crosshair stays on for
    /// its template's `LockOnTime`, within its lock range.
    fn track_lock(&mut self, f: &Field<'_>, dt: f32) {
        let Some((time, range)) = self.launcher.lock_on.filter(|_| {
            self.weapon == self.launcher.slot() && self.second.is_some() && f.player.aiming
        }) else {
            self.lock = None;
            return;
        };
        let (eye, dir) = Self::aim_ray(f.player);
        let range = if range > 0.0 { range } else { ROCKET_RANGE };
        let on = f
            .physics
            .cast_ray_vehicle(eye, dir, range, None)
            .and_then(|(_, id)| id);
        self.lock = match (on, self.lock) {
            (Some(id), Some((was, t))) if was == id => Some((id, (t + dt).min(time))),
            (Some(id), _) => Some((id, 0.0)),
            (None, _) => None,
        };
    }

    /// With a homing launcher up (one whose template has a
    /// `HomingWeapon`): the vehicle it is locking on and how far the lock
    /// has come, 0 to 1, if any. From the 360 code (the lock update,
    /// `0x82294318`): the share is 1 less the lock's time left over the
    /// weapon's `LockOnTime`, 1 when there is none to wait.
    pub fn homing(&self) -> Option<Option<(VehicleId, f32)>> {
        let (time, _) = self.launcher.lock_on?;
        if self.weapon != self.launcher.slot() || self.second.is_none() {
            return None;
        }
        Some(self.lock.map(|(id, t)| (id, lock_share(t, time))))
    }

    /// The vehicle a homing launcher has locked on, once held long enough.
    pub fn locked(&self) -> Option<VehicleId> {
        let (time, _) = self.launcher.lock_on?;
        self.lock.filter(|&(_, t)| t >= time).map(|(id, _)| id)
    }

    fn launch(&mut self, f: &mut Field<'_>) {
        if !self.spend_launcher_round() {
            return;
        }
        self.fired.rockets += 1;
        let (eye, dir) = Self::aim_ray(f.player);
        let from = Self::muzzle(f, f.arsenal.of_gun(&self.launcher));
        // Aim the rocket from the launcher at what the crosshair is on.
        let goal = cast_shot(f.physics, f.people, eye, dir, ROCKET_RANGE, None, None)
            .map_or(eye + dir * ROCKET_RANGE, |h| eye + dir * h.0);
        // Its template's speed (`Velocity` times `HumanBoost`: the RPG
        // rocket's 25 x 2).
        let velocity = (goal - from).normalize_or(dir) * self.launcher.speed(ROCKET_SPEED);
        let homing = self
            .locked()
            .zip(self.launcher.ammo.and_then(|a| a.homing))
            .map(|(t, h)| crate::homing::Homing::new(Guide::Vehicle(t), h));
        self.last_launch = Some((from, goal));
        self.projectiles.push(Projectile::Rocket {
            at: from,
            velocity,
            flown: 0.0,
            shell: false,
            model: None,
            owner: None,
            fired_by: None,
            blast: self.launcher.blast(),
            direct: self
                .launcher
                .ammo
                .map_or(OwnDamage::default(), |a| a.own_damage(true)),
            homing,
            key: self.launcher.ammo.and_then(|a| a.key),
            army: false,
            round: None,
            gravity: self.launcher.ammo.map_or(0.0, |a| a.gravity),
            noise: self.launcher.ammo.and_then(|a| a.noise),
            wobble: None,
            look: None,
        });
        // Its flash, and the back-blast that links, in the barrel's frame:
        // its emitter gives off along +Z, out of the muzzle. The alpha's
        // stand-ins only where the data names none.
        if !self.flash_fx(Some(self.launcher.feel), from, fx_turn(velocity)) {
            self.effect(
                Effect::Flash {
                    at: from,
                    dir: velocity.normalize_or(dir),
                    size: RPG_FLASH,
                },
                FLASH_TIME * 1.6,
            );
            // The back-blast: a puff of smoke behind the launcher.
            let back = from - velocity.normalize_or(dir) * 1.4;
            self.effect(
                Effect::Smoke {
                    at: back,
                    size: 0.7,
                },
                1.2,
            );
            self.game_fx.push(GameFx {
                template: FxTemplate::Name(fx::BACK_BLAST.to_owned()),
                at: from,
                hold: None,
                turn: fx_turn(velocity),
                owner: None,
                surface: None,
            });
        }
        self.sounds.push(Sound::Launch {
            at: from,
            set: self.launcher.feel.sound_set,
        });
        alarm(f.people, f.player.character.position);
    }

    /// Fires the grenade launcher at what the crosshair is on: the round
    /// is lobbed to come down there when it can reach (the lower arc),
    /// else as far as it goes that way. The template gives the round's
    /// speed and fall, not how the game aims it. An empty clip loads from
    /// the stored rounds; with none, nothing fires.
    fn lob(&mut self, f: &mut Field<'_>) {
        if !self.spend_launcher_round() {
            return;
        }
        self.fired.lobbed += 1;
        let (eye, dir) = Self::aim_ray(f.player);
        let from = Self::muzzle(
            f,
            f.arsenal
                .of_gun(&self.launcher)
                .or(f.arsenal.launcher.as_ref())
                .or(f.arsenal.rifle.as_ref()),
        );
        let goal = cast_shot(f.physics, f.people, eye, dir, ROCKET_RANGE, None, None)
            .map_or(eye + dir * ROCKET_RANGE, |h| eye + dir * h.0);
        let scale = self.launcher.ammo.map_or(1.0, |a| a.gravity);
        let speed = self.launcher.speed(LOB_SPEED);
        let velocity =
            lob_round(from, goal, speed, scale).unwrap_or_else(|| farthest(goal - from, speed));
        self.projectiles.push(Projectile::Round {
            look: None,
            at: from,
            velocity,
            flown: 0.0,
            gravity: Some(self.launcher.ammo.map_or(1.0, |a| a.gravity)),
            blast: self.launcher.blast(),
        });
        if !self.flash_fx(Some(self.launcher.feel), from, fx_turn(velocity)) {
            self.effect(
                Effect::Flash {
                    at: from,
                    dir: velocity.normalize_or(dir),
                    size: LOB_FLASH,
                },
                FLASH_TIME * 1.4,
            );
        }
        self.sounds.push(Sound::Lob {
            at: from,
            set: self.launcher.feel.sound_set,
        });
        alarm(f.people, f.player.character.position);
    }

    /// Drops a bomb from the bay of vehicle `i` she drives, if it has one:
    /// it leaves with the vehicle's own velocity and bursts where it
    /// lands, as a grenade launcher's round does.
    fn drop_bomb(&mut self, f: &mut Field<'_>, i: usize) {
        let Some(v) = f.vehicles.get(i) else { return };
        let (Some(bay), Some(id), false) = (v.spec.bomb_bay, v.id, v.wrecked) else {
            return;
        };
        let Some(body) = f.physics.vehicle_transform(id) else {
            return;
        };
        self.bomb_reload = bay.gap;
        self.bombs_dropped += 1;
        let at = body.transform_point3(bay.at);
        self.projectiles.push(Projectile::Round {
            look: None,
            at,
            velocity: f.physics.vehicle_velocity(id),
            flown: 0.0,
            blast: bay.blast,
            gravity: None,
        });
        eprintln!("bomb bay: bomb {} dropped at {at:.1}", self.bombs_dropped);
    }

    /// Fires the gun on the turret of vehicle `i`, which she drives, at
    /// what the crosshair is on: a cannon (a tank's, the Stryker's) fires
    /// a shell that bursts like a rocket, anything else's a machine gun.
    /// Fires the gun of vehicle `i` she drives, or with `coax` the machine
    /// gun beside a tank's cannon (along it).
    /// Vehicle `i`'s weapon of `priority` for the seat she rides, as its
    /// template mounts it: rounds or rockets from its hardpoints in turn,
    /// at the crosshair, by its weapon's and ammunition's templates. A
    /// tank's driver fires its cannon as [`Combat::vehicle_fire`] does.
    /// False if that seat has no such weapon.
    fn mounted_fire(&mut self, f: &mut Field<'_>, i: usize, priority: usize) -> bool {
        let Some(gap) = self.fire_mount(f, i, self.seat, priority, None) else {
            return false;
        };
        // What the frame came late is carried into the next wait, as the
        // 360's shot loop does (0x82283A10), so the weapon keeps its rate;
        // no more than a round of it, and none from before the pull.
        let first = self.mount_held.get(priority) != Some(&Some((i, self.seat)));
        let wait = if priority == 0 {
            &mut self.reload
        } else {
            &mut self.mg_reload
        };
        let late = if first { 0.0 } else { wait.clamp(-gap, 0.0) };
        *wait = late + gap;
        true
    }

    /// Fires vehicle `i`'s weapon of `priority` for armed seat `seat`
    /// ([`armed_seats`]' index) at `goal`, else at her crosshair, and with
    /// it those coupled to fire together with it (a pair of machine guns:
    /// 0x82283A10, [`m2_engine::weapons::mounted`]). The seconds until it
    /// may fire again; `None` if that seat has no such weapon (or is a
    /// tank driver's, whose cannon [`Combat::vehicle_fire`] fires).
    fn fire_mount(
        &mut self,
        f: &mut Field<'_>,
        i: usize,
        seat: usize,
        priority: usize,
        goal: Option<Vec3>,
    ) -> Option<f32> {
        let v = f.vehicles.get(i)?;
        let &name = armed_seats(v).get(seat)?;
        if seat == 0 && v.spec.cannon() {
            return None;
        }
        let guns: Vec<_> = (v.coupled(name, priority).into_iter())
            .map(|(m, twin)| (m.clone(), twin))
            .collect();
        let mut wait = None;
        for (k, (m, twin)) in guns.iter().enumerate() {
            let gap = self.fire_gun(f, (i, seat, priority, k), (m, *twin), goal)?;
            wait = Some(gap.max(wait.unwrap_or(0.0)));
        }
        wait
    }

    /// Fires mounted weapon `m`, the `k`th of those coupled to fire
    /// together in `mount` (vehicle, armed seat, priority, `k`), with its
    /// twin number ([`crate::scene::ParkedVehicle::coupled`]): rounds or
    /// rockets from its hardpoints in turn, by its weapon's and
    /// ammunition's templates ([`Combat::fire_mount`]).
    fn fire_gun(
        &mut self,
        f: &mut Field<'_>,
        (i, seat_ix, priority, k): (usize, usize, usize, usize),
        (m, twin): (&m2_engine::weapons::Mounted, usize),
        goal: Option<Vec3>,
    ) -> Option<f32> {
        let gap = m.gap();
        // Her shot takes a round from its clip, and an empty clip fires
        // nothing ([`crate::scene::ParkedVehicle::take_round`]). With
        // endless ammunition that pull reloads it, and it may fire in the
        // next frame (0x8242E7A0, 0x82285548: no wait of its own).
        if goal.is_none() && !f.vehicles.get_mut(i)?.take_round(m, twin) {
            if self.endless_ammo {
                f.vehicles.get_mut(i)?.reload_mount(m, twin);
                return Some(0.0);
            }
            return Some(gap);
        }
        let v = f.vehicles.get(i)?;
        let (Some(id), false) = (v.id, v.wrecked) else {
            return Some(gap);
        };
        let Some(body) = f.physics.vehicle_transform(id) else {
            return Some(gap);
        };
        // Its hardpoints in turn, where the model has them (on the turret,
        // turned with it); else the gun's muzzle, else its nose.
        let turn = self.ripple % m.nodes.len().max(1);
        let node = m.nodes.get(turn).copied().flatten();
        self.ripple += 1;
        let (lo, hi) = v.spec.bounds;
        // Turned and tilted with its turret (her seat's aimer, or the main
        // turret it sits on).
        let local = match node {
            Some(n) => v
                .spec
                .node_place(n, v.turret, &v.aims)
                .map_or(v.spec.rest[n].w_axis.truncate(), |m| m.w_axis.truncate()),
            None => v
                .spec
                .muzzle_pose(v.turret, v.gun)
                .map_or(Vec3::new(0.0, (lo.y + hi.y) * 0.5, hi.z), |(p, _)| p),
        };
        let from = body.transform_point3(local);
        // Its flash is turned as the node its weapon names for it is
        // (`MuzzleFlashHardpoint`, 0x82283A10): a SAM box's nodes lie on
        // their backs, so that its back blast goes out behind.
        let flash_turn = v
            .spec
            .flash_turn(m.weapon.feel.flash_hardpoint, node, v.turret, &v.aims)
            .map(|q| body.to_scale_rotation_translation().1 * q);
        let hers = goal.is_none();
        let goal = goal.unwrap_or_else(|| Self::aim_point(f.physics, f.people, f.player, Some(id)));
        let forward = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
        let to_goal = (goal - from).normalize_or(forward);
        // Hers from a turret her seat aims: at the crosshair once the gun
        // is laid on it, else where its barrel points (as the main gun,
        // [`Combat::vehicle_fire`]), so never outside its arc.
        let barrel = node
            .filter(|_| hers)
            .and_then(|n| v.spec.barrel_of(n, v.turret, &v.aims))
            .map(|d| body.transform_vector3(d).normalize_or(forward));
        let along_barrel = barrel.filter(|b| to_goal.angle_between(*b) > LAID);
        let aim = along_barrel.unwrap_or(to_goal);
        let flash_turn = flash_turn.or_else(|| fx_turn(aim));
        let w = &m.weapon;
        if self.ripple == 1 {
            eprintln!(
                "vehicle fire: {} ({:?}, {:.0} a minute) from node {node:?} at {from:.2}, {} hardpoints, ammo {:.0} m/s {:?}",
                w.name,
                w.flight(),
                w.rate_of_fire,
                m.nodes.len(),
                w.ammo.velocity,
                w.ammo.burst().map(|b| (b.radius, b.damage))
            );
        }
        let ammo = w.ammo;
        self.firing = ammo.template;
        // From the 360 code: whoever takes a seat becomes its gun's holder
        // (0x8242E380 for a player, 0x822EE8E8 for an AI gunner), and
        // 0x82286078 marks the gun with the player that holder is, if any
        // (its +0x1C, looked up in the pool 0x83657FA8). Only her rounds
        // get `HumanBoost`, shells and rockets too (0x82298208).
        let speed = m2_engine::weapons::launch_speed(ammo.velocity, ammo.human_boost, hers);
        // From the 360 code: a vehicle's gun fires through the same shot
        // loop as hers (0x82283A10), so each round strays from its aim
        // within the weapon's own cone as it stands, which the round then
        // widens and which settles between shots (0x822838B0, 0x8227F7A8;
        // [`m2_engine::weapons::stray_360`]). Its trigger counts as held
        // between rounds no more than two gaps apart (inferred).
        let feel = w.feel;
        // (Each hardpoint's weapon has a cone of its own.)
        let mount = (i, seat_ix, priority, k + turn);
        let own_gap = w.gap();
        let stray = |c: &mut Self| c.mount_stray(mount, &feel, own_gap, aim);
        let one = stray(self);
        let look = (w.flight() != m2_engine::weapons::Flight::Round).then(|| {
            self.mount_launches = self.mount_launches.wrapping_add(1);
            Look {
                template: ammo.template,
                model: ammo.model,
                id: self.mount_launches,
            }
        });
        if let Some(l) = look.filter(|_| hers) {
            eprintln!(
                "vehicle launch {}: {} ({:?}) from node {node:?} at {from:.1}, ammo {:08x} at {speed:.0} m/s, model {}, {:.1} deg off the nose, {}",
                l.id,
                w.name,
                w.flight(),
                l.template,
                match l.model {
                    Some(m) if f.arsenal.by_model.contains_key(&m) => format!("{m:08x}"),
                    Some(m) => format!("{m:08x} not loaded (a stand-in drawn)"),
                    None => "not named (a stand-in drawn)".to_owned(),
                },
                aim.angle_between(forward).to_degrees(),
                match along_barrel {
                    Some(b) => format!(
                        "along its barrel, {:.1} deg off the crosshair's point {goal:.1}",
                        b.angle_between(to_goal).to_degrees()
                    ),
                    None => format!("at the crosshair's point {goal:.1}"),
                },
            );
        }
        match w.flight() {
            m2_engine::weapons::Flight::Round => {
                for k in 0..w.pellets.max(1) {
                    let line = aim;
                    let aim = if k == 0 { one } else { stray(self) };
                    let reach = round_reach(from, aim);
                    let hit = cast_shot(f.physics, f.people, from, aim, reach, None, Some(id));
                    let to = hit.map_or(from + aim * reach, |h| from + aim * h.0);
                    self.log_round(
                        f.physics,
                        &format!("mount {i}/{seat_ix}/{priority} {}", w.name),
                        from,
                        from + line * (goal - from).length(),
                        aim,
                        hit.map(|_| to),
                    );
                    self.round_seen(&ammo, (from, to), hers);
                    let damage = ammo.damage_at(hit.map_or(reach, |h| h.0));
                    let on_props = RIFLE_DAMAGE * damage / CARBINE_ROUND;
                    if let Some((d, Some(j))) = hit
                        && self.round_on_person(
                            f.people,
                            j,
                            (damage, ammo.hero),
                            ammo.key,
                            aim * SHOT_PUSH,
                            Some(from + aim * d),
                        )
                    {
                        self.remarks.push(Remark::Kill(f.people.victim_words(j)));
                    }
                    // A crew's round on her, on foot, as a soldier's is:
                    // near enough its line and nothing before her.
                    if self.crew_firing
                        && !self.seat_shields_her(f)
                        && let Some(her) = self.target(f.player, true)
                    {
                        let along = (her - from).dot(aim).max(0.0);
                        let blocked = hit.is_some_and(|h| h.0 < along - 1.0);
                        if !blocked && (from + aim * along).distance(her) < 0.45 {
                            let cell = self.hero_scale(ammo.key);
                            let taken = damage * cell;
                            self.hit_events.push(Hit {
                                at: her,
                                round: self.firing,
                                kind: ammo.key.unwrap_or(0),
                                struck: Struck::Her,
                                cell: Some(cell),
                            });
                            let lost = self.hurt_player(f, taken, Some(from));
                            let gunner = f.vehicles.get(i).map_or_else(String::new, |v| {
                                format!("the crew of {} with its {}", v.spec.label, m.weapon.name)
                            });
                            self.log_round_on_her(&gunner, from, her, lost);
                            self.tally.taken_rounds += lost;
                            self.tally.rounds_on_her += u32::from(lost > 0.0);
                        }
                    }
                    if let Some((t, None)) = hit {
                        let round = match ammo.key {
                            Some(k) if k == m2_assets::name_hash("Bullet") => Round::Bullet,
                            _ => Round::BulletLarge,
                        };
                        self.round_on_vehicle(f, (from, aim, t), (damage, round), Some(id));
                        self.hit_explosives_in(f.explosives, from + aim * t, on_props);
                    }
                }
                let case = case_behind(f.arsenal, w.model, from, aim);
                self.gun_fired(
                    Some(w.feel),
                    (from, case),
                    (aim, flash_turn),
                    MG_FLASH,
                    None,
                );
            }
            m2_engine::weapons::Flight::Lobbed => {
                let speed = speed.max(1.0);
                let velocity = lob_round(from, goal, speed, ammo.gravity).unwrap_or(aim * speed);
                let velocity = Quat::from_rotation_arc(aim, one) * velocity;
                self.projectiles.push(Projectile::Round {
                    look,
                    at: from,
                    velocity,
                    flown: 0.0,
                    gravity: Some(ammo.gravity),
                    blast: ammo.burst(),
                });
                self.flash_fx(Some(w.feel), from, flash_turn);
                self.sounds.push(Sound::Lob {
                    at: from,
                    set: w.feel.sound_set,
                });
            }
            _ => {
                // A TOW flies on its mount's wire (0x82293660: kind 3,
                // no target, steered at its weapon's point).
                let wired = w
                    .seeker
                    .filter(|s| s.kind == m2_engine::weapons::TOW)
                    .and(ammo.homing)
                    .map(|h| crate::homing::Homing::new(Guide::Wire((i, seat_ix)), h));
                if wired.is_some() {
                    eprintln!("homing: a TOW from vehicle {i} seat {seat_ix} flies on its wire");
                }
                let homing = self.crew_homing.take().or(wired);
                let round = if homing.is_some() {
                    self.scripts.fired(ammo.template, from)
                } else {
                    None
                };
                self.projectiles.push(Projectile::Rocket {
                    at: from,
                    velocity: one * speed.max(1.0),
                    flown: 0.0,
                    shell: false,
                    model: None,
                    owner: Some(id),
                    fired_by: None,
                    blast: ammo.burst(),
                    direct: ammo.own_damage(hers),
                    homing,
                    key: ammo.key,
                    army: self.crew_firing,
                    round,
                    gravity: ammo.gravity,
                    noise: ammo.noise,
                    wobble: None,
                    look,
                });
                if !self.flash_fx(Some(w.feel), from, flash_turn) {
                    self.effect(
                        Effect::Flash {
                            at: from,
                            dir: aim,
                            size: MG_FLASH,
                        },
                        FLASH_TIME,
                    );
                }
                self.sounds.push(Sound::Launch {
                    at: from,
                    set: w.feel.sound_set,
                });
            }
        }
        alarm(f.people, from);
        Some(gap)
    }

    /// One round's way out of vehicle weapon `mount` (vehicle, seat,
    /// weapon, which of those coupled) feeling as `feel`, `gap` seconds
    /// between its rounds, aimed along `aim`: within its cone as it stands, settled since its last
    /// round, which the round then widens (0x82283A10, 0x822838B0,
    /// 0x8227F7A8; see [`Combat::fire_mount`]).
    fn mount_stray(
        &mut self,
        mount: (usize, usize, usize, usize),
        feel: &Feel,
        gap: f32,
        aim: Vec3,
    ) -> Vec3 {
        let now = self.clock;
        let (mut bloom, last) = self
            .mount_blooms
            .get(&mount)
            .copied()
            .unwrap_or((m2_engine::weapons::Bloom::default(), f32::NEG_INFINITY));
        let since = (now - last).min(60.0);
        bloom.settle(feel, since, gap, since <= 2.0 * gap, false);
        let cone = feel.cone(bloom.added);
        bloom.shot(feel);
        self.mount_blooms.insert(mount, (bloom, now));
        let (a, b) = (self.random(), self.random());
        let dir = m2_engine::weapons::stray_360(aim, cone, feel.center_bias(), a, b);
        self.last_stray = (cone, dir.angle_between(aim).to_degrees());
        dir
    }

    /// With [`Combat::log_rounds`]: a vehicle round's line, aimed at
    /// `goal` along `aim`, gone along `dir` from `from`, and where it
    /// meets the world (`at`, else the first hit along its line).
    fn log_round(
        &self,
        physics: &Physics,
        what: &str,
        from: Vec3,
        goal: Vec3,
        dir: Vec3,
        at: Option<Vec3>,
    ) {
        if !self.log_rounds {
            return;
        }
        let at = at.or_else(|| {
            physics
                .cast_ray(from, dir, 1000.0)
                .map(|(d, _)| from + dir * d)
        });
        let (cone, off) = self.last_stray;
        let miss = at.map(|p| {
            let along = (p - from).dot(dir).max(0.0);
            (from + (goal - from).normalize_or_zero() * along).distance(p)
        });
        eprintln!(
            "vfire round: {what} from {from:.1} aimed at {goal:.1}, {off:.3} deg off its aim in a {cone:.2} deg cone; hits {} ({} m off the aim line)",
            at.map_or("nothing".to_owned(), |p| format!("{p:.1}")),
            miss.map_or("-".to_owned(), |m| format!("{m:.2}")),
        );
    }

    /// Those riding with her in vehicle `i`'s gunner seats (friendly
    /// soldiers she called in with the horn: [`People::man_guns`], one to a
    /// seat with a gun, after the driver's) work their seat's turret as she
    /// would from it: each turns the turret its seat names
    /// (`ControllerTurret`, [`m2_engine::vehicle::Aimer`]) toward the
    /// nearest of those fighting her within its first weapon's
    /// `WeaponHint` range, at the turret's speeds and within its arc, and
    /// fires once he is inside its arc and tilt, in the bursts its `WeaponHint`
    /// gives soldiers ([`gunner_pulls`]), each round strayed in the
    /// weapon's own cone ([`Combat::fire_mount`]).
    ///
    /// Provenance: from the 360 code, an AI rider's attack behaviour
    /// (`TurretAttack`, 0x822B7C10, registered by name at 0x822B5638) is
    /// the soldiers' own attack (0x822C95D8, then 0x822C2678): it gives
    /// the rider a target, and the seat's turret is what turns to it, as
    /// for her; it may fire once he is inside the turret's arc and tilt,
    /// not waiting for the turret to get there
    /// ([`TurretRecord::reaches`](m2_engine::seats::TurretRecord::reaches),
    /// 0x822EF8C8); a seat with no turret fires only inside its weapon's
    /// `MaxAimAngleAi` cone round the vehicle's nose (0x822CAB34; turning
    /// to face him otherwise is the driver's, here hers). Inferred: that
    /// the turret then turns at its record's speeds within its arc. Without a weapon hint,
    /// [`GUNNER_RANGE`] (the 360's range without a hint).
    fn gunners_fire(&mut self, f: &mut Field<'_>, dt: f32) {
        let Some(i) = f.player.driving.filter(|&i| i < f.vehicles.len()) else {
            self.gunner_wait.clear();
            self.gunner_cycle.clear();
            self.gunner_pulled.clear();
            self.gunner_clips.clear();
            self.gunner_wander.clear();
            return;
        };
        let seats = armed_seats(&f.vehicles[i]);
        let riders = f.people.gunners().min(seats.len().saturating_sub(1));
        self.gunner_wait.resize(riders, 0.0);
        self.gunner_cycle.resize(riders, Default::default());
        self.gunner_pulled.resize(riders, false);
        self.gunner_clips.resize(riders, Default::default());
        self.gunner_wander.resize(riders, Default::default());
        let aims = f.people.gunner_aims();
        let Some(body) = f.vehicles[i]
            .id
            .and_then(|id| f.physics.vehicle_transform(id))
        else {
            return;
        };
        let centre = body.transform_point3(Vec3::ZERO);
        let foes: Vec<Vec3> = f
            .people
            .npcs
            .iter()
            .filter(|n| n.alive && n.faction.is_some_and(|x| f.people.fights_for(x)))
            .map(|n| n.character.position + Vec3::Y * 1.2)
            .collect();
        // Her gunners ride with her: in her view as her vehicle is.
        let seen = crate::npc::in_view(self.pilot_view, centre);
        for (k, &aims) in aims.iter().enumerate().take(riders) {
            self.gunner_wait[k] -= dt;
            self.gunner_cycle[k].tick(dt);
            self.gunner_clips[k].tick(dt);
            let seat = k + 1;
            if seat == self.seat {
                continue;
            }
            let v = &mut f.vehicles[i];
            let Some(m) = v
                .spec
                .armed
                .iter()
                .find(|m| m.seat == seats[seat] && m.priority == 0)
            else {
                continue;
            };
            let hint = m.weapon.hint;
            let (near, far) = hint.map_or((0.0, GUNNER_RANGE), |h| (h.min_range, h.range));
            let gap = m.gap();
            let size = m2_engine::weapons::AiClip::size(m);
            let aim_ai = m.weapon.aim_ai;
            let Some(at) = foes
                .iter()
                .copied()
                .filter(|p| (near..=far).contains(&p.distance(centre)))
                .min_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)))
            else {
                continue;
            };
            let mut wander = self.gunner_wander[k];
            self.wander_step(&mut wander, aims, None, dt);
            self.gunner_wander[k] = wander;
            // Her seat's turret, turned toward him at its pace.
            let laid = match v.spec.aimer_of_seat(seats[seat]) {
                Some(a) => {
                    v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
                    let tm = self.turret_motion.entry(i).or_default();
                    tm.aim_rates.resize(v.spec.aimers.len(), 0.0);
                    tm.centring.resize(v.spec.aimers.len(), false);
                    tm.centring[a] = false;
                    let want = (v.spec).lay_aimer(
                        a,
                        &mut v.aims,
                        &mut tm.aim_rates,
                        body,
                        v.turret,
                        at,
                        dt,
                    );
                    let margin = m2_engine::weapons::ai_turret_margin(m.weapon.aim_ai);
                    v.spec.aimers[a].record.reaches(want, margin)
                }
                // A fixed gun: inside its weapon's cone round the nose
                // ([`m2_engine::weapons::ai_aim_cosine`]).
                None => {
                    let nose = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
                    (at - centre).normalize_or(nose).dot(nose)
                        > m2_engine::weapons::ai_aim_cosine(m.weapon.aim_ai)
                }
            };
            if !laid || self.gunner_wait[k] > 0.0 || !self.gunner_clips[k].gunner_empty(size) {
                continue;
            }
            let dist = at.distance(centre);
            let pulls = gunner_pulls(&mut self.gunner_cycle[k], hint.as_ref(), dist, seen);
            // Its burst over, the gunner lets go (0x822832F8; inferred:
            // when its fire cycle turns the trigger off).
            if std::mem::replace(&mut self.gunner_pulled[k], pulls) && !pulls {
                self.sounds.push(Sound::TriggerUp {
                    at: centre,
                    npc: true,
                });
            }
            if !pulls {
                continue;
            }
            let wandered = wander.aim(centre, at);
            let at = m2_engine::gunner_aim::mounted_aim(centre, at, wandered, aim_ai);
            if self.fire_mount(f, i, seat, 0, Some(at)).is_some() {
                self.gunner_clips[k].shot(size);
                self.gunner_wait[k] = gap;
                self.gunner_rounds += 1;
            }
        }
    }

    /// The `Accuracy` and `Honorable` of the rider in vehicle `v`'s seat
    /// `seat`: his own template's `Ai`, as his mind has them (0x822D7D50).
    /// A seat no crew list names has the port's stand-in, a plain VZ
    /// soldier's (invented).
    fn rider_aim(&self, v: &ParkedVehicle, seat: u32) -> (f32, f32) {
        let d = m2_engine::ai::AiProfile::default();
        crate::ride::Ride::of(v)
            .rider(seat)
            .and_then(|who| self.rider_aims.get(&who.to_ascii_lowercase()))
            .copied()
            .unwrap_or((d.accuracy, d.honorable))
    }

    /// How much she faces away from one aiming at her from `from`, the
    /// cosine: from the 360 code (0x822BFAC0) by where her camera looks.
    /// `None` with her in a vehicle, which is no person (inferred: that it
    /// is then the vehicle he aims at).
    fn her_back(&self, f: &Field<'_>, from: Vec3) -> Option<f32> {
        if f.player.driving.is_some() {
            return None;
        }
        let facing = f.player.facing;
        let looks = self
            .pilot_view
            .map_or(Vec3::new(facing.sin(), 0.0, facing.cos()), |(_, ahead)| {
                ahead
            });
        let line = self.target(f.player, true)? - from;
        Some(looks.normalize_or_zero().dot(line.normalize_or_zero()))
    }

    /// One think of a vehicle gunner's wandering aim, as a soldier's
    /// ([`AimWander`]). From the 360 code: a turret's, car's, boat's and
    /// tank's gunner runs the soldiers' fire control (0x822C95D8), which
    /// moves the weapon's aim point by his own `accuracy` and `honorable`
    /// (0x822CB030, 0x822BFD90). `away`: how much she faces away; `None`
    /// for any target but her on foot, for which `Honorable` counts nothing
    /// (0x822BFAC0).
    fn wander_step(
        &mut self,
        wander: &mut AimWander,
        (accuracy, honorable): (f32, f32),
        away: Option<f32>,
        dt: f32,
    ) {
        let (s, k) = AimWander::miss(accuracy, honorable, away.unwrap_or(-1.0));
        wander.step(s, k, dt, || {
            m2_engine::weapons::normal_pick(|| self.random())
        });
    }

    /// The vehicles whose crews have settled on her: one entry (the
    /// vehicle's place in the scene's list) for each armed seat whose
    /// foe she is.
    pub fn crews_on_her(&self) -> Vec<usize> {
        self.crews
            .iter()
            .filter(|(_, gun)| gun.slot.who == Some(crate::npc::HER))
            .map(|(&(i, _), _)| i)
            .collect()
    }

    /// The seats of vehicle `i`, a `v`, whose crew's guns have just fired:
    /// those between one round and the next (for `--crew-gun-check`).
    pub(crate) fn crew_seats_firing(&self, i: usize, v: &ParkedVehicle) -> Vec<u32> {
        let seats = armed_seats(v);
        (self.crews.iter())
            .filter(|((of, _), gun)| *of == i && gun.wait > 0.0)
            .filter_map(|(&(_, seat), _)| seats.get(seat).copied())
            .collect()
    }

    /// The vehicles whose guns have a foe, each with where that foe is
    /// and whether it is a vehicle, its first seat's that has one.
    pub fn crew_foes(&self, driving: bool) -> Vec<(usize, Vec3, bool)> {
        let mut foes: Vec<(usize, usize, Vec3, bool)> = self
            .crews
            .iter()
            .filter_map(|(&(i, seat), gun)| {
                let who = gun.slot.who?;
                let vehicle = if who == crate::npc::HER {
                    driving
                } else {
                    who >= crate::npc::VEHICLES && who != crate::npc::ORDERED
                };
                Some((i, seat, gun.at?, vehicle))
            })
            .collect();
        foes.sort_by_key(|f| (f.0, f.1));
        foes.dedup_by_key(|f| f.0);
        foes.into_iter().map(|f| (f.0, f.2, f.3)).collect()
    }

    /// The armies' crewed vehicles go for those at war with their army,
    /// as a soldier does ([`m2_engine::ai_target`]): each armed seat's
    /// mind offers its slot whom it can see within its weapon's range,
    /// lays the gun on the one it settles on, and fires by its hint's
    /// bursts, as her gunners do ([`gunners_fire`](Self::gunners_fire)),
    /// leading it as the 360's gunners do ([`m2_engine::gunner_aim`]; the
    /// watch sees it each look, not each 0.25 s, and from the vehicle's
    /// middle, not its muzzle: inferred).
    /// `Vision` 1.25 is vehicles' (from samples). She is one of those they
    /// choose among, if their army fights her and she isn't disguised
    /// ([`People::fights_for`](crate::npc::People::fights_for)).
    fn crews_fire(&mut self, f: &mut Field<'_>, dt: f32) {
        const VISION: f32 = 1.25;
        let driven = f.player.driving;
        let mark = self.her_mark(f);
        for i in 0..f.vehicles.len() {
            let v = &f.vehicles[i];
            let Some(side) = v.army() else { continue };
            if v.wrecked || Some(i) == driven || v.spec.armed.is_empty() {
                continue;
            }
            let Some(body) = v.id.and_then(|id| f.physics.vehicle_transform(id)) else {
                continue;
            };
            let centre = body.transform_point3(Vec3::Y);
            let seats = armed_seats(v);
            let fights_her = f.people.fights_for(side);
            let her = self
                .target(f.player, true)
                .filter(|_| fights_her)
                .map(|at| (crate::npc::HER, at, f.people.seen_at()));
            for (seat, &mount) in seats.iter().enumerate() {
                let v = &f.vehicles[i];
                // Nobody at it: it does not fire, and has no foe ([`manned`]).
                if !manned(v, mount) {
                    self.crews.remove(&(i, seat));
                    continue;
                }
                let Some(m) = v
                    .spec
                    .armed
                    .iter()
                    .find(|m| m.seat == mount && m.priority == 0)
                else {
                    continue;
                };
                let hint = m.weapon.hint;
                let seeker = m.weapon.seeker.filter(|s| s.locks());
                let tow = m
                    .weapon
                    .seeker
                    .filter(|s| s.kind == m2_engine::weapons::TOW);
                let guided = m.weapon.ammo.homing;
                let skip = v.id;
                let (near, far) = hint.map_or((0.0, GUNNER_RANGE), |h| (h.min_range, h.range));
                let gap = m.gap();
                let size = m2_engine::weapons::AiClip::size(m);
                let aim_ai = m.weapon.aim_ai;
                let (speed, fall) = (m.weapon.ammo.velocity, m.weapon.ammo.gravity);
                let aimer = v.spec.aimer_of_seat(mount);
                // What it is ordered at ([`crate::orders`]), if anything.
                let g = v.guid.or(v.spot.map(|s| s.0));
                let told = g.and_then(|g| self.ordered.get(&g)).and_then(|o| {
                    let its = |t: &&crate::orders::Target| {
                        t.seat.map_or(t.driver && seat == 0, |s| s == mount)
                    };
                    o.iter().find(its)
                });
                let gun = self.crews.entry((i, seat)).or_default();
                // She is no foe of theirs any more (disguised as one of them,
                // say): dropped at once, not held as one out of sight is
                // (0x822E0D68). Not where an order has them at her.
                let on_her = gun.slot.who == Some(crate::npc::HER);
                let ordered_at_her = told.is_some_and(|t| t.who == crate::npc::HER);
                if on_her && !fights_her && !ordered_at_her {
                    (gun.slot, gun.at) = Default::default();
                    (gun.watch, gun.unseen) = Default::default();
                }
                gun.wait -= dt;
                gun.cycle.tick(dt);
                gun.clip.tick(dt);
                gun.look -= dt;
                if gun.look <= 0.0 {
                    gun.look = CREW_LOOK;
                    let current = gun.at.map(|a| a.distance(centre));
                    let held = gun.at.filter(|_| gun.slot.who.is_some());
                    let held_slot = gun.slot;
                    gun.at = None;
                    let mut best = gun.slot;
                    if best.who == Some(crate::npc::ORDERED) {
                        best.clear();
                    }
                    let seen = f.people.foes_of(side, centre);
                    for (who, at, visibility) in seen.into_iter().chain(her) {
                        let d = at.distance(centre);
                        let in_slot = best.who == Some(who);
                        let reach = VISION * visibility * if in_slot { 1.5 } else { 1.0 };
                        if !(near..=far).contains(&d) || d > reach {
                            continue;
                        }
                        let to = at - centre;
                        let clear = (d - 2.5).max(0.5);
                        let hit = f.physics.cast_ray_past(
                            centre + to.normalize_or(Vec3::Z) * 2.5,
                            to.normalize_or(Vec3::Z),
                            clear - 2.5,
                            v.id.expect("it has a body"),
                        );
                        // A gun fires only along a clear line (inferred: a soldier's
                        // fight keeps him from firing blind; a crew has no such step).
                        if hit.is_none() {
                            // How well seen (0x822E89B0); what each carries is not
                            // rated against a vehicle here yet, so no threat.
                            let seen = m2_engine::ai_target::visible(d, reach);
                            let worth = m2_engine::ai_target::worth(0.0, false);
                            let score =
                                m2_engine::ai_target::score(d, current, in_slot, worth, seen);
                            best.offer(who, score);
                            if best.who == Some(who) {
                                gun.at = Some(at);
                            }
                        }
                    }
                    // Its target out of sight: it keeps the aim point it
                    // had, firing there, until [`CREW_LOST`] has gone by
                    // (0x822C95D8).
                    match (gun.at, held) {
                        (None, Some(at)) if crew_holds(gun.unseen + CREW_LOOK) => {
                            gun.unseen += CREW_LOOK;
                            gun.at = Some(at);
                            best = held_slot;
                        }
                        _ => gun.unseen = 0.0,
                    }
                    // Ordered at something ([`crate::orders`]): before a foe
                    // it sees only if the order outranks one. No look for a
                    // clear line: what it is told to hit would stop it.
                    if let Some(t) = told
                        && (gun.at.is_none() || t.outranks_a_foe())
                        && (near..=far).contains(&t.at.distance(centre))
                    {
                        gun.at = Some(t.at);
                        best.clear();
                        best.offer(t.who, 1.0);
                    }
                    if gun.slot.who != best.who {
                        gun.watch = Default::default();
                    }
                    if gun.slot.who != best.who
                        && let Some(at) = gun.at
                    {
                        eprintln!(
                            "war: a {side} {} goes for {:?} at {:.0} m",
                            v.spec.label,
                            best.who,
                            at.distance(centre)
                        );
                    }
                    gun.slot = if gun.at.is_some() {
                        best
                    } else {
                        Default::default()
                    };
                }
                // A homing gun names her vehicle while it goes for her, and
                // its lock runs (360 0x822AE598, 0x82294B70).
                let on_her = gun.slot.who == Some(crate::npc::HER) && mark.is_some();
                // The vehicle as the scripts know it, if theirs.
                let theirs = f.vehicles[i].guid.or(f.vehicles[i].spot.map(|s| s.0));
                if let Some(s) = seeker {
                    if gun.seeking.owner == 0 {
                        self.lockers += 1;
                        gun.seeking.owner = self.lockers;
                    }
                    if on_her {
                        gun.seeking.named = crate::homing::NAMED;
                    }
                    let physics = &*f.physics;
                    let event = gun.seeking.tick(dt, &s, centre, mark, |o, d, r| {
                        physics.cast_ray_vehicle(o, d, r, skip).and_then(|h| h.1)
                    });
                    if let Some(e) = event {
                        self.warnings.hear(gun.seeking.owner, e);
                        self.scripts
                            .post(e, crate::homing::Locker::crew(theirs, gun.seeking.owner));
                    }
                }
                let Some(at) = gun.at else { continue };
                let gun_on_her = gun.slot.who == Some(crate::npc::HER);
                // Where a round will find it, and how much it falls on the way.
                gun.watch.see(at, dt);
                let seen = gun.watch.velocity;
                let at = m2_engine::gunner_aim::aim(centre, at, seen, seen, true, at, speed, fall);
                // A TOW mount's wire runs along its gun as it is laid
                // ([`tow_wire_line`]), not toward where the crew wants it.
                if let Some(s) = tow {
                    let own = skip.expect("it has a body");
                    let (from, dir) = tow_wire_line(&f.vehicles[i], body, mount);
                    if !self.wires.contains_key(&(i, seat)) {
                        eprintln!(
                            "homing: crew wire of vehicle {i} seat {seat} runs along its gun from {from:.1} along {dir:.2}"
                        );
                    }
                    self.wires
                        .entry((i, seat))
                        .or_default()
                        .aim(from, dir, s.range, |o, d, r| {
                            f.physics.cast_ray_past(o, d, r, own).map(|h| h.0)
                        });
                }
                let (wait, empty) = (gun.wait, gun.clip.gunner_empty(size));
                // His own aim wanders off it; the gun is laid on `at`.
                let mut wander = gun.wander;
                let aims = self.rider_aim(&f.vehicles[i], mount);
                let her = gun_on_her.then(|| self.her_back(f, centre)).flatten();
                self.wander_step(&mut wander, aims, her, dt);
                self.crews.entry((i, seat)).or_default().wander = wander;
                let v = &mut f.vehicles[i];
                let laid = match aimer {
                    Some(a) => {
                        v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
                        let tm = self.turret_motion.entry(i).or_default();
                        tm.aim_rates.resize(v.spec.aimers.len(), 0.0);
                        tm.centring.resize(v.spec.aimers.len(), false);
                        tm.centring[a] = false;
                        let want = (v.spec).lay_aimer(
                            a,
                            &mut v.aims,
                            &mut tm.aim_rates,
                            body,
                            v.turret,
                            at,
                            dt,
                        );
                        let margin = m2_engine::weapons::ai_turret_margin(aim_ai);
                        v.spec.aimers[a].record.reaches(want, margin)
                    }
                    None => {
                        let nose = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
                        (at - centre).normalize_or(nose).dot(nose)
                            > m2_engine::weapons::ai_aim_cosine(aim_ai)
                    }
                };
                if !laid || wait > 0.0 || !empty {
                    continue;
                }
                // Its fire control's cycle: bursts and pauses by the
                // distance, the pause doubled out of her view.
                let seen = crate::npc::in_view(self.pilot_view, centre);
                let gun = self.crews.entry((i, seat)).or_default();
                let pulls = gunner_pulls(&mut gun.cycle, hint.as_ref(), at.distance(centre), seen);
                let let_go = std::mem::replace(&mut gun.pulled, pulls) && !pulls;
                if let_go {
                    self.sounds.push(Sound::TriggerUp {
                        at: centre,
                        npc: true,
                    });
                }
                if !pulls {
                    continue;
                }
                // ... and it holds its fire until locked, each missile
                // locked afresh (0x822AE598, 0x82293660).
                self.crew_homing = None;
                self.scripts.disarm();
                if seeker.is_some() && on_her {
                    let gun = self.crews.entry((i, seat)).or_default();
                    if gun.seeking.lock.locked().is_none() {
                        continue;
                    }
                    let (events, target) = gun.seeking.lock.launched();
                    for (e, t) in events {
                        if mark.map(|m| m.id) == Some(t) {
                            self.warnings.hear(gun.seeking.owner, e);
                            let locker = crate::homing::Locker::crew(theirs, gun.seeking.owner);
                            self.scripts.post(e, locker);
                        }
                    }
                    self.crew_homing = target
                        .zip(guided)
                        .map(|(t, h)| crate::homing::Homing::new(Guide::Vehicle(t), h));
                    self.homing_fired += 1;
                    eprintln!("homing: a crew's gun locked on her vehicle fires");
                }
                self.crew_firing = true;
                let wandered = wander.aim(centre, at);
                let at = m2_engine::gunner_aim::mounted_aim(centre, at, wandered, aim_ai);
                let fired = self.fire_mount(f, i, seat, 0, Some(at)).is_some();
                self.crew_firing = false;
                if fired {
                    f.people.war_tally.0 += 1;
                    let gun = self.crews.entry((i, seat)).or_default();
                    gun.clip.shot(size);
                    gun.wait = gap;
                }
            }
        }
    }

    /// AI pilots' guns ([`pilot_shots`](Self::pilot_shots)): each fires
    /// its first mount's weapon at the point its pilot asks, each round
    /// strayed in its own cone ([`Combat::fire_mount`]), as her gunners' rounds are
    /// ([`gunners_fire`](Self::gunners_fire)). From the 360 code: a
    /// pilot's `HeliAttack` fires through its seat's weapon at the
    /// target's lead (0x822B0578, 0x822AE598), in the cycles of the AI's
    /// fire control ([`m2_engine::weapons::FireHint::cycle`], 0x822F0098).
    /// Each time its cycle runs out a new one starts: its burst that long,
    /// the next after the burst and the pause, the pause twice as long
    /// when the gunship is behind her camera (more than 90 degrees off
    /// its heading, seen from above: 0x822EC720) and a fifth as long on
    /// an attack run. While the burst lasts it holds the trigger (the
    /// weapon's own rate); a single-shot weapon fires one round as each
    /// cycle starts. Inferred: that both timers count down with the frame.
    /// Each weapon fires from its clip ([`m2_engine::weapons::AiClip`],
    /// from the 360 code): a pilot's refills each time he lets go, a
    /// gunner's once it is empty.
    fn pilots_fire(&mut self, f: &mut Field<'_>, dt: f32) {
        self.pilot_log -= dt;
        if self.pilot_log <= 0.0 {
            self.pilot_log = 15.0;
            if self.pilot_rounds != [0; 2] {
                eprintln!(
                    "pilots fire: {} rounds by pilots, {} by gunners so far, {} shots held back by an empty clip",
                    self.pilot_rounds[0], self.pilot_rounds[1], self.pilot_dry
                );
            }
        }
        for g in self.pilot_guns.values_mut() {
            g.cycle.tick(dt);
            g.wait -= dt;
            for c in &mut g.clips {
                c.tick(dt);
            }
        }
        let shots = std::mem::take(&mut self.pilot_shots);
        for s in shots {
            let i = s.vehicle;
            let Some(v) = f.vehicles.get(i) else {
                continue;
            };
            let Some(&seat) = armed_seats(v).get(s.seat) else {
                continue;
            };
            let Some(m) = v
                .spec
                .armed
                .iter()
                .find(|m| m.seat == seat && m.priority == s.priority)
            else {
                continue;
            };
            let hint = m.weapon.hint;
            let size = m2_engine::weapons::AiClip::size(m);
            let Some(from) =
                v.id.and_then(|id| f.physics.vehicle_transform(id))
                    .map(|b| b.transform_point3(Vec3::ZERO))
            else {
                continue;
            };
            let seen = self.pilot_view.is_some_and(|(eye, ahead)| {
                let d = (from - eye).normalize_or_zero();
                ahead.x * d.x + ahead.z * d.z > PILOT_VIEW_COS
            });
            let g = self.pilot_guns.entry((i, s.seat)).or_default();
            let trigger = g.cycle.trigger(hint.as_ref(), s.dist, seen, s.run);
            let fire = match trigger {
                m2_engine::weapons::Trigger::One => true,
                m2_engine::weapons::Trigger::Hold => g.wait <= 0.0,
                m2_engine::weapons::Trigger::Off => false,
            };
            // The pilot reloads whenever he lets go, a gunner only once
            // his clip is empty ([`m2_engine::weapons::AiClip`]).
            let pilot = s.seat == 0;
            if g.clips.len() <= s.priority {
                g.clips.resize(s.priority + 1, Default::default());
            }
            let clip = &mut g.clips[s.priority];
            if pilot && trigger == m2_engine::weapons::Trigger::Off {
                clip.pilot_off(size);
            }
            if trigger == m2_engine::weapons::Trigger::Off {
                self.sounds.push(Sound::TriggerUp {
                    at: from,
                    npc: true,
                });
            }
            let loaded = if pilot {
                clip.can_fire(size)
            } else {
                clip.gunner_empty(size)
            };
            if fire && !loaded {
                self.pilot_dry += 1;
            }
            // Their aim wanders off her. From the 360 code: a helicopter's
            // pilot's twice in a think while he holds the trigger (0x822AE598
            // wanders the point and has 0x822CB030 wander that again), a
            // turret of his being laid on the first.
            let mut wander = self.pilot_guns[&(i, s.seat)].wander;
            let (aims, aim_ai) = (self.rider_aim(v, seat), m.weapon.aim_ai);
            let turret = v.spec.aimer_of_seat(seat).is_some();
            let away = self.her_back(f, from);
            let heli = s.lead.is_none();
            self.wander_step(&mut wander, aims, away, dt);
            let first = wander;
            if heli && trigger != m2_engine::weapons::Trigger::Off {
                self.wander_step(&mut wander, aims, away, dt);
            }
            self.pilot_guns.entry((i, s.seat)).or_default().wander = wander;
            if !fire || !loaded {
                continue;
            }
            // A gunner leads her and aims up by its round's drop
            // ([`m2_engine::gunner_aim`], 0x822C95D8).
            let at = s.lead.map_or(s.at, |l| {
                m2_engine::gunner_aim::aim(
                    from, s.at, l.velocity, l.watched, true, s.at, l.speed, l.gravity,
                )
            });
            let point = if heli { first.aim(from, at) } else { at };
            let laid = if heli && turret { point } else { at };
            let wandered = wander.aim(from, point);
            let at = m2_engine::gunner_aim::mounted_aim(from, laid, wandered, aim_ai);
            if let Some(gap) = self.fire_mount(f, i, s.seat, s.priority, Some(at)) {
                let g = self.pilot_guns.entry((i, s.seat)).or_default();
                g.wait = gap;
                if let Some(c) = g.clips.get_mut(s.priority) {
                    c.shot(size);
                }
                self.pilot_rounds[usize::from(s.seat > 0)] += 1;
            }
        }
    }

    fn vehicle_fire(&mut self, f: &mut Field<'_>, i: usize, coax: bool) {
        let Some(v) = f.vehicles.get(i) else {
            return;
        };
        let (Some(id), Some(muzzle), false) = (v.id, v.spec.muzzle, v.wrecked) else {
            return;
        };
        let cannon = v.spec.cannon();
        // A cannon with no shells left is silent; only a tank has a
        // machine gun beside its gun.
        if (!coax && v.rounds() == Some(0)) || (coax && !cannon) {
            return;
        }
        // Its templates give it no weapon: nothing beside a main gun of
        // its own, and without one nothing at all.
        if v.spec.gunless() || (coax && v.spec.unarmed) {
            return;
        }
        let Some(body) = f.physics.vehicle_transform(id) else {
            return;
        };
        let gun = v.spec.tuning.gun;
        // Its machine gun as its template arms it (the AMX-30's "Mounted
        // Heavy MG (Tank) (VZ)"; see
        // [`m2_engine::weapons::machine_gun`]). A template that mounts no
        // such gun has none to fire.
        let mg = match m2_engine::weapons::machine_gun(&v.spec.armed) {
            m2_engine::weapons::MachineGun::Mounted(w) => Some(w.clone()),
            m2_engine::weapons::MachineGun::Unmounted if coax || !cannon => return,
            _ => None,
        };
        let (from, barrel) = v
            .spec
            .muzzle_pose(v.turret, v.gun)
            .unwrap_or((muzzle, Vec3::Z));
        let (from, barrel) = (
            body.transform_point3(from),
            body.transform_vector3(barrel).normalize_or(Vec3::Z),
        );
        let goal = Self::aim_point(f.physics, f.people, f.player, Some(id));
        // At the crosshair once the gun is laid on it; until then, where
        // the barrel points.
        let to_goal = (goal - from).normalize_or(barrel);
        let aim = if to_goal.angle_between(barrel) <= LAID {
            to_goal
        } else {
            barrel
        };
        if cannon && !coax {
            // Its template's rate of fire (45 a minute for the AMX-30's)
            // and shell speed.
            self.reload = gun.map_or(CANNON_RELOAD, |g| 60.0 / g.rate_of_fire.max(1.0));
            // Its shell strays as every gun's round does, within its
            // weapon's own cone ([`Combat::mount_stray`]; 0x82283A10).
            let line = aim;
            let aim = match gun.and_then(|g| self.feels.get(&g.weapon).copied()) {
                Some(feel) => self.mount_stray((i, usize::MAX, 0, 0), &feel, self.reload, aim),
                None => {
                    self.last_stray = (0.0, 0.0);
                    aim
                }
            };
            self.log_round(
                f.physics,
                "cannon shell",
                from,
                from + line * (goal - from).length(),
                aim,
                None,
            );
            // As hers, with her boost ([`Combat::fire_mount`]): the
            // AMX-30's 72 m/s twice over.
            let speed = gun.map_or(SHELL_SPEED, |g| {
                let boost = self.shells.get(&g.weapon).map_or(1.0, |a| a.human_boost);
                m2_engine::weapons::launch_speed(g.velocity, boost, true).max(1.0)
            });
            let burn = gun.and_then(|g| g.flash).unwrap_or(CANNON_FLASH_TIME);
            // Its muzzle flash's own blast (a tank gun's: 150 within 8 m,
            // ahead of the barrel), as the 360 spawns the flash.
            if let Some(b) = gun
                .and_then(|g| self.feels.get(&g.weapon))
                .and_then(|feel| feel.flash_blast)
            {
                self.muzzle_blasts
                    .push((b, from, m2_engine::blast_cover::heading(barrel)));
            }
            // Its gun template's round's blast and kind (a tank shell's
            // explosion); without one, the alpha's own blast.
            // Its shell's `GravityScale` too (0 on the AMX-30's and the
            // other cannon shells; 1 on the Blast Cannon's).
            let shell = gun.and_then(|g| self.shells.get(&g.weapon));
            let model = shell.and_then(|a| a.model);
            let (blast, key, direct, gravity) = shell
                .map_or((None, None, OwnDamage::default(), 0.0), |a| {
                    (a.burst(), a.key, a.own_damage(true), a.gravity)
                });
            // A main gun that is a TOW (the M2A3's) flies on its wire.
            let homing = tow_of(v, self.seat)
                .and_then(|(_, h)| h)
                .map(|h| crate::homing::Homing::new(Guide::Wire((i, self.seat)), h));
            if homing.is_some() {
                eprintln!("homing: her TOW from vehicle {i} flies on its wire");
            }
            self.projectiles.push(Projectile::Rocket {
                at: from,
                velocity: aim * speed,
                flown: 0.0,
                shell: homing.is_none(),
                model,
                owner: Some(id),
                fired_by: None,
                blast,
                direct,
                homing,
                key,
                army: self.crew_firing,
                round: None,
                gravity,
                noise: None,
                wobble: None,
                look: None,
            });
            if let Some(v) = f.vehicles.get_mut(i) {
                v.fired += 1;
            }
            // Its own gun's flash, along the barrel; the alpha's stand-ins
            // only where the data names none.
            let feel = gun.and_then(|g| self.feels.get(&g.weapon).copied());
            if !self.flash_fx(feel, from, fx_turn(barrel)) {
                self.effect(
                    Effect::Flash {
                        at: from,
                        dir: aim,
                        size: CANNON_FLASH,
                    },
                    burn,
                );
                self.effect(
                    Effect::Fire {
                        at: from + aim * 0.8,
                        size: CANNON_FIREBALL,
                    },
                    burn,
                );
                self.effect(
                    Effect::Smoke {
                        at: from + aim * 1.5,
                        size: 1.5,
                    },
                    1.5,
                );
            }
            self.sounds.push(Sound::Cannon {
                at: from,
                set: gun
                    .and_then(|g| self.feels.get(&g.weapon))
                    .and_then(|f| f.sound_set),
            });
        } else if let Some(w) = mg {
            // A tank's machine gun carries its template's clip and no more
            // (300 rounds, counted down in the gun box); run out, it is
            // silent, as the cannon is.
            if cannon {
                match f.vehicles.get_mut(i).filter(|v| v.machine_gun().is_some()) {
                    Some(v) if v.machine_gun().is_some_and(|(_, left)| left == 0) => return,
                    Some(v) => v.mg_fired += 1,
                    None => {}
                }
            }
            // Its own machine gun's rate, round and look and sound.
            if coax {
                self.mg_reload = w.gap();
            } else {
                self.reload = w.gap();
            }
            let ammo = w.ammo;
            self.firing = ammo.template;
            // Its round strays as every gun's does ([`Combat::mount_stray`]).
            let line = aim;
            let aim = self.mount_stray((i, usize::MAX, 1, 0), &w.feel, w.gap(), aim);
            let reach = round_reach(from, aim);
            let hit = cast_shot(f.physics, f.people, from, aim, reach, None, Some(id));
            let to = hit.map_or(from + aim * reach, |h| from + aim * h.0);
            self.log_round(
                f.physics,
                &format!("coax {}", w.name),
                from,
                from + line * (goal - from).length(),
                aim,
                hit.map(|_| to),
            );
            self.round_seen(&ammo, (from, to), true);
            let damage = ammo.damage_at(hit.map_or(reach, |h| h.0));
            if let Some((d, Some(j))) = hit
                && self.round_on_person(
                    f.people,
                    j,
                    (damage, ammo.hero),
                    ammo.key,
                    aim * SHOT_PUSH,
                    Some(from + aim * d),
                )
            {
                self.remarks.push(Remark::Kill(f.people.victim_words(j)));
            }
            if let Some((t, None)) = hit {
                let round = match ammo.key {
                    Some(k) if k == m2_assets::name_hash("Bullet") => Round::Bullet,
                    _ => Round::BulletLarge,
                };
                self.round_on_vehicle(f, (from, aim, t), (damage, round), Some(id));
                self.hit_explosives_in(
                    f.explosives,
                    from + aim * t,
                    RIFLE_DAMAGE * damage / CARBINE_ROUND,
                );
            }
            let case = case_behind(f.arsenal, w.model, from, aim);
            self.gun_fired(
                Some(w.feel),
                (from, case),
                (aim, fx_turn(barrel)),
                MG_FLASH,
                None,
            );
        } else {
            if coax {
                self.mg_reload = TANK_MG_GAP;
            } else {
                self.reload = MG_GAP;
            }
            let reach = round_reach(from, aim);
            let hit = cast_shot(f.physics, f.people, from, aim, reach, None, Some(id));
            // A vehicle's machine gun with no template read: the alpha's
            // own flash and the rifle's shot.
            self.gun_fired(None, (from, None), (aim, None), MG_FLASH, None);
            if let Some((_, Some(j))) = hit {
                let soldier = f.people.npcs[j].soldier;
                f.people.npcs[j].how = crate::npc::How::Shot;
                if f.people.npcs[j].hurt(MG_DAMAGE, aim * SHOT_PUSH) && soldier {
                    self.remarks.push(Remark::Kill(f.people.victim_words(j)));
                }
                self.hits += 1;
            }
            if let Some((t, None)) = hit {
                self.round_on_vehicle(f, (from, aim, t), MG_ON_VEHICLE, Some(id));
                self.hit_explosives_in(f.explosives, from + aim * t, MG_DAMAGE);
            }
        }
        alarm(f.people, from);
    }

    /// Whether car `id` lies on its roof, its time running or run out.
    pub fn lies_on_roof(&self, id: VehicleId) -> bool {
        self.on_roof.get(&id).is_some_and(|r| r.over)
    }

    /// A car left on its roof for 5 s is taken to where it burns
    /// ([`m2_engine::durability::OnRoof`]), and burns out from there as
    /// any does. Inferred: the damage carries no kind, so no cell of the
    /// damage table cuts it (its message names none), and it is no one's.
    /// One already burning is let alone (the 360's sum comes to a little
    /// under none then).
    fn burn_upturned(&mut self, f: &mut Field<'_>, dt: f32) {
        use m2_engine::durability::{OnRoof, roof_damage};
        let mut on_roof = std::mem::take(&mut self.on_roof);
        for (i, v) in f.vehicles.iter_mut().enumerate() {
            let Some(id) = v.id else { continue };
            if v.wrecked || !v.spec.is_car() {
                on_roof.remove(&id);
                continue;
            }
            let Some(at) = f.physics.vehicle_transform(id) else {
                on_roof.remove(&id);
                continue;
            };
            let flipped = f.physics.vehicle_flipped(id, true) == Some(true);
            if !flipped && !on_roof.contains_key(&id) {
                continue;
            }
            let r: &mut OnRoof = on_roof.entry(id).or_default();
            let was = r.over;
            let up = at.transform_vector3(Vec3::Y).normalize_or_zero().y;
            let speed = f.physics.vehicle_velocity(id).length();
            let under = crate::game::under_water(f.physics, v, at);
            let out = r.step(flipped, up, speed, under, dt);
            if r.over && !was {
                eprintln!("roof: the {} lies on its roof", v.spec.label);
            }
            if !r.over {
                on_roof.remove(&id);
            }
            let Some(below) = v.spec.tuning.burns_below.filter(|_| out) else {
                continue;
            };
            let most = v.most_health();
            let damage = roof_damage(most - v.damage, below);
            if !damage.is_finite() || damage <= 0.0 {
                continue;
            }
            eprintln!(
                "roof: the {} catches fire on its roof: {:.1} of its {most:.0} health left, it burns below {below:.0}",
                v.spec.label,
                most - v.damage - damage,
            );
            self.blame = Blame::Keep;
            self.hurt_vehicle(f.physics, v, i, damage);
            self.blame = Blame::Hers;
            v.hit -= damage / most;
        }
        self.on_roof = on_roof;
    }

    /// Vehicles hurt below their `TickDamage` health burn down until they
    /// are wrecked.
    fn burn_vehicles(&mut self, f: &mut Field<'_>, dt: f32) {
        for i in 0..f.vehicles.len() {
            let v = &mut f.vehicles[i];
            let Some(below) = v.spec.tuning.burns_below else {
                continue;
            };
            if self.hijack_vehicle != Some(i)
                && !v.wrecked
                && v.damage > 0.0
                && v.most_health() - v.damage <= below
            {
                self.blame = Blame::Keep;
                self.hurt_vehicle(f.physics, v, i, BURN_DOWN * dt);
                self.blame = Blame::Hers;
                // Burning down is no one's hit.
                v.hit -= BURN_DOWN * dt / v.most_health().max(1e-3);
            }
        }
    }

    /// She is put out of a vehicle that sank under her: 100 of her health
    /// (from footage: Xenia, 120 -> 19.6 as the seat lets her go, three
    /// runs 100.1-100.5; what posts it in the 360 code is not traced),
    /// stopped by the scripts' health clamp as any hit is (Xenia, Jennifer
    /// at 100 of 100: 100 -> 3.00 in one sample, then she swam: the
    /// clamp's floor, [`CLAMP_FLOOR`], 0x822889F8). With no clamp set it
    /// has no floor, as any hit's there, and she dies of it (on the next
    /// step, [`Self::sank_dead`]). The vehicle itself is not wrecked: it stays whole at the bottom.
    ///
    /// A hit like any other: her quiet time, after which her health comes
    /// back ([`REGEN_AFTER`]), starts again from it. Before, it didn't:
    /// sat still in the sinking car for over 4 s, she healed 25 x 1/60 =
    /// 0.42 on the very next step (q760: 3.42 against Xenia's 3.00).
    pub fn sank_out(&mut self) {
        if self.untouchable() {
            return;
        }
        if self.hurts.len() >= MAX_HURTS {
            self.hurts.remove(0);
        }
        self.hurts.push((SANK_OUT, None));
        self.quiet = 0.0;
        let floor = if self.health_clamp {
            self.clamp_floor()
        } else {
            0.0
        };
        self.hp = (self.hp - SANK_OUT).max(floor.min(self.hp));
        self.sank_dead = self.hp < crate::death::DEATH_BELOW;
    }

    fn wreck(&mut self, physics: &mut Physics, v: &mut ParkedVehicle, i: usize) {
        if v.wrecked {
            return;
        }
        v.wrecked = true;
        let hers = v.id.is_some_and(|id| self.hurt_by_her.contains(&id));
        self.wrecked_now.push((i, hers));
        if let Some(id) = v.id {
            physics.wreck_vehicle(id);
            // Its death launch, on its rebuilt body, before this step's
            // physics; its blasts push a step later ([`Self::part_blasts`]),
            // as Xenia's runs show (phys3-6). From the 360 code: the car
            // death handler (0x82205BE0) queues PgHavokManager's one-step
            // action (0x82155040 -> 0x8215D978), run after the rebuild
            // pass (0x82152780) in the manager's update. Inferred: every
            // vehicle wrecked here is its kind 2 (scale 1).
            let (rx, rz) = (self.random() * 2.0, self.random() * 2.0);
            let launch = m2_engine::durability::death_launch(rx, rz, 1.0);
            let before = physics.vehicle_velocity(id);
            physics.set_vehicle_velocity(id, before + launch);
            self.launched = Some(before + launch);
            eprintln!(
                "wreck: the {} is launched {launch:.2} (|{:.2}|) from {before:.2}",
                v.spec.label,
                launch.length()
            );
        }
        // Its body's destroyed state now: the explosions it starts push it
        // a step later ([`Self::part_blasts`] runs before this in the next
        // step, after its physics). Xenia phys8a (counter c69, then c70):
        // the launch lands at once in the death frame (world +0x84 and
        // +0x80 both 0), the explosions' level-only write in the next
        // frame while the world is locked (+0x84 = 1), flushed after its
        // step as deferred pushes (0x82644F18). The rebuilt body takes the
        // old one's speed first; the port keeps one body, so it keeps it.
        v.follow_health();
        self.wrecks.push((i, 0.0));
    }

    /// A `label` just wrecked ([`Combat::wrecked_now`]), as something for
    /// her to remark on: only if what wrecked it was `hers`. `words` are
    /// those true of it, `hostile` whether its side stands against her.
    ///
    /// From the 360 code: a killing hit posts `Destroy` for the victim, for
    /// who dealt it and for one person within 20 m of them (0x822882C0,
    /// the last not ported); the line said is then one of the speaker's own
    /// table that fits the thing destroyed. From samples: of the heroes'
    /// tables only Mattias's has a set for a vehicle, a hostile `APC`.
    pub fn remark_wreck(&mut self, label: &str, hers: bool, mut words: Vec<u32>, hostile: bool) {
        eprintln!(
            "voice: the {label} is wrecked, {}: {}",
            if hers {
                "by the player"
            } else {
                "not by the player"
            },
            match (hers, hostile) {
                (false, _) => "no line is due",
                (true, false) => "no enemy's, no line is due",
                (true, true) => "a line only if their table has one for it",
            }
        );
        if !hers {
            return;
        }
        self.remarks.push(if hostile {
            words.push(m2_engine::chatter_lines::TargetWord::Enemy.hash());
            Remark::Kill(words)
        } else {
            Remark::Wreck
        });
    }

    /// Wrecks vehicle `i` in the next step, after its part blasts, as
    /// damage would mid-step (its launch at once, its blasts a step
    /// later): for `--wreck-blast-check`.
    pub fn wreck_now(&mut self, i: usize) {
        self.wreck_due = Some(i);
    }

    /// Forgets the vehicle that was in slot `i` of the scene's: another
    /// has it now ([`crate::scene::Scene::reused_since`]).
    pub fn forget_vehicle(&mut self, i: usize) {
        self.wrecks.retain(|w| w.0 != i);
        self.wreck_due = self.wreck_due.filter(|&w| w != i);
        self.turret_motion.remove(&i);
        self.rider_spots.retain(|s| s.vehicle != i);
        self.rider_kills.retain(|k| k.0 != i);
        // Its guns': their foe, lock, wire, clip, waits and cone.
        self.crews.retain(|k, _| k.0 != i);
        self.wires.retain(|k, _| k.0 != i);
        self.pilot_guns.retain(|k, _| k.0 != i);
        self.mount_blooms.retain(|k, _| k.0 != i);
        // The fires that rode on it.
        let on = vehicle_owner(i);
        (self.ignitors.areas).retain(|a| a.owner.is_none_or(|o| o.0 != on));
    }

    /// Gives the vehicle in slot `i` a gunner settled on her, and one of
    /// everything else kept of a vehicle's guns, riders and fires.
    #[cfg(test)]
    pub fn settle_crew_for_test(&mut self, i: usize) {
        let gun = self.crews.entry((i, 0)).or_default();
        gun.slot.who = Some(crate::npc::HER);
        gun.at = Some(Vec3::ZERO);
        self.wires.insert((i, 0), Default::default());
        self.pilot_guns.insert((i, 0), Default::default());
        self.mount_blooms.insert((i, 0, 0, 0), Default::default());
        self.ignitors.areas.push(m2_engine::fire::FireArea {
            template: 1,
            at: Vec3::ZERO,
            ignitor: m2_engine::fire::Ignitor {
                radius: 1.0,
                least: 0.0,
                most: 0.0,
            },
            left: None,
            held: None,
            owner: Some((vehicle_owner(i), Vec3::ZERO)),
            from: None,
            others: false,
            hurt: false,
        });
    }

    /// How much of [`settle_crew_for_test`](Self::settle_crew_for_test)'s
    /// is kept, all told.
    #[cfg(test)]
    pub fn gun_states_for_test(&self) -> usize {
        self.crews.len()
            + self.wires.len()
            + self.pilot_guns.len()
            + self.mount_blooms.len()
            + self.ignitors.areas.len()
    }

    /// The blasts vehicles' part states set off: each effect a state
    /// started since the last step ([`m2_engine::vehicle_damage::PartDamage::take_started`])
    /// that is an explosion goes off where its node is, with its
    /// `PhysicalLink`s' blasts at the same place (plus each link's
    /// offset), all in the same step: its damage, wear and push on every
    /// vehicle it reaches, the one whose blast it is too.
    ///
    /// From the 360 code: a state's `StartEmitter` (0x8222FA30) resolves
    /// its effect's template, takes the world transform of the node it
    /// names on the object (0x8241E720) and spawns the template there
    /// (0x82409B38); the object's `PhysicalLink`s spawn with it at its
    /// transform and the link's own (0x82408C30 -> 0x82409AA8); each
    /// `Explosive` among them builds an area-damage entity (0x82291440)
    /// that hurts and pushes. On a car's death its body takes `DestroyMsg`
    /// ([`m2_engine::vehicle_damage::PartDamage::body_destroyed`]), whose
    /// state starts `fx_Explosion_Large` (7 m, 160 to 150, `Explosion`),
    /// linking `Explosion (RPG Frag)` (15 m, 300 to 40, `Bullet`): the two
    /// area-damage objects Xenia saw on the death frame.
    fn part_blasts(&mut self, f: &mut Field<'_>) {
        let mut due = Vec::new();
        for (i, v) in f.vehicles.iter_mut().enumerate() {
            let (Some(p), Some(dm)) = (v.parts.as_mut(), v.spec.damage.as_deref()) else {
                continue;
            };
            let started = p.take_started();
            let Some(body) = v.id.and_then(|id| f.physics.vehicle_transform(id)) else {
                continue;
            };
            for (_, fx, n) in started {
                let Some(blasts) = self.wreck_blasts.get(&fx) else {
                    continue;
                };
                let at = body.transform_point3(dm.node_at(n));
                for &(offset, b) in blasts {
                    let here = at + body.transform_vector3(offset);
                    eprintln!(
                        "wreck: the {} sets off {:08x} at {here:.1} ({:.0} m, {:.0} to {:.0}, push {:.0}, key {:08x})",
                        v.spec.label,
                        b.template,
                        b.radius,
                        b.damage,
                        b.min_damage,
                        b.max_force,
                        b.key.unwrap_or(0)
                    );
                    due.push((here, b, i));
                    self.part_blasts_fired.push(b.template);
                }
            }
        }
        for (at, b, i) in due {
            // The wreck she rode spares her: thrown clear of it, she took
            // nothing from its blasts in Xenia (rounds 2-3).
            self.spare_her = self.rider_of == Some(i);
            let id = f.vehicles[i].id;
            let others = id.is_some_and(|id| self.struck_by_others.contains(&id));
            let was = others.then(|| self.by_another(f));
            if !others {
                self.blame = Blame::Keep;
            }
            self.explode_keyed(f, at, Some(b), b.key);
            self.blame = Blame::Hers;
            self.hers_again(f, was);
            self.spare_her = false;
        }
    }

    /// Vehicles running into each other, body to body: as a pair meets,
    /// the crash's size is [`m2_engine::durability::crash_size`] of both
    /// masses at the speed they closed at along the contact normal
    /// (before the step that met), and each takes
    /// [`m2_engine::durability::crash_damage`] of it with the damage
    /// table's cell for its own `ModifierKey` row and the other's key's
    /// column (`Car` where its template names none): a `Car` takes twice
    /// the hundredth from a car or a tank, a `Tank` none, and nothing
    /// under size 5 or past no more than 1. The part where they met takes the same. Returns the
    /// crashes, for the log: (struck vehicle, the other, closing speed,
    /// damage it took, where they met: the deepest point of contact). From the 360 code: the size, floor, hundredth and
    /// cells (0x82162BB8, 0x82163758, 0x8228B5F0, 0x82287CF8). Inferred:
    /// one crash per meeting (the 360 sends one for each new contact),
    /// and the `DamageModifier` multiplier (a body landing on another
    /// from above) is left out.
    pub fn vehicle_crashes(
        &mut self,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
    ) -> Vec<(usize, usize, f32, f32, Vec3)> {
        let mut now = std::collections::HashSet::new();
        let mut met = Vec::new();
        for (i, v) in vehicles.iter().enumerate() {
            let Some(a) = v.id else { continue };
            for (b, at, normal) in physics.vehicle_bumps(a) {
                let pair = if (a, b) < (b, a) { (a, b) } else { (b, a) };
                if now.insert(pair)
                    && !self.bumping.contains(&pair)
                    && let Some(j) = vehicles.iter().position(|w| w.id == Some(b))
                {
                    met.push((i, j, at, normal));
                }
            }
        }
        self.bumping = now;
        let kind = m2_assets::name_hash(m2_engine::durability::RAM_KIND);
        let mut out = Vec::new();
        for (i, j, at, normal) in met {
            let (Some(a), Some(b)) = (vehicles[i].id, vehicles[j].id) else {
                continue;
            };
            let relative = physics.vehicle_velocity_before(a) - physics.vehicle_velocity_before(b);
            let closing = relative.dot(normal).abs();
            // Heard whether or not it damages: the first vehicle's key's
            // row against the second's column.
            let column = vehicles[j].spec.tuning.key.unwrap_or(kind);
            let damaging = match (self.damage_table.as_ref(), vehicles[i].spec.tuning.key) {
                (Some(t), Some(row)) => t.scale(row, column).unwrap_or(0.0) > 0.0,
                _ => false,
            };
            self.contacts.push(Contact {
                vehicle: i,
                met: Met::Vehicle(j),
                at,
                normal,
                closing,
                mass: vehicles[i].spec.mass + vehicles[j].spec.mass,
                damaging,
            });
            // The first side's one-off multiplier, else the second's
            // (0x82162BB8), taken from it.
            let scale = self
                .crash_scale
                .remove(&a)
                .or_else(|| self.crash_scale.remove(&b))
                .unwrap_or(1.0);
            let size = scale
                * m2_engine::durability::crash_size(
                    vehicles[i].spec.mass,
                    vehicles[j].spec.mass,
                    closing,
                );
            if size < m2_engine::durability::CRASH_FLOOR {
                continue;
            }
            self.crashes.push((at, size));
            self.meetings.push((i, j, size, at));
            self.meetings.push((j, i, size, at));
            for (struck, other) in [(i, j), (j, i)] {
                if vehicles[struck].wrecked {
                    continue;
                }
                // Its own key's row, the other's key's column (0x82287CF8);
                // a template naming none counts as a car's.
                let column = vehicles[other].spec.tuning.key.unwrap_or(kind);
                let cell = match (self.damage_table.as_ref(), vehicles[struck].spec.tuning.key) {
                    (Some(t), Some(row)) => t.scale(row, column).unwrap_or(0.0),
                    _ => 0.0,
                };
                let damage = m2_engine::durability::crash_damage(size, cell);
                if damage <= 0.0 {
                    out.push((struck, other, closing, 0.0, at));
                    continue;
                }
                let v = &mut vehicles[struck];
                if let Some(body) = v.id.and_then(|id| physics.vehicle_transform(id)) {
                    v.hit_parts(body, at, damage);
                }
                self.blame = if self.driven == Some(other) || self.driven == Some(struck) {
                    Blame::Hers
                } else {
                    Blame::NotHers
                };
                self.hurt_vehicle(physics, v, struck, damage);
                self.blame = Blame::Hers;
                out.push((struck, other, closing, damage, at));
            }
        }
        out
    }

    /// What `met` are heard as: a [`Contact`] each, as one that stands
    /// gives. From the 360 code: a body that gives way posts the same
    /// collision event as a fixed one (0x82163758 weighs either; 0x82162BB8
    /// to queue 0x8320C6F0, heard by 0x8235E3A8). One the vehicle leaned on
    /// already was heard then.
    pub fn met_loose(
        &mut self,
        vehicles: &[ParkedVehicle],
        key_of: impl Fn(m2_engine::StaticKey) -> Option<u32>,
        met: Vec<LooseMet>,
    ) {
        for m in met {
            let Some(v) = vehicles.get(m.vehicle) else {
                continue;
            };
            if v.id
                .is_some_and(|id| self.bumping_statics.contains(&(id, m.key)))
            {
                continue;
            }
            self.contacts.push(Contact {
                vehicle: m.vehicle,
                met: Met::Static(m.key),
                at: m.at,
                normal: Vec3::ZERO,
                closing: m.closing.max(0.0),
                mass: v.spec.mass + m.mass,
                damaging: self.world_cell(v, key_of(m.key)) > 0.0,
            });
        }
    }

    /// The damage table's cell for vehicle `v` against a thing of the world
    /// of key `key` (none: `Any`).
    fn world_cell(&self, v: &ParkedVehicle, key: Option<u32>) -> f32 {
        let any = m2_assets::name_hash("Any");
        match (self.damage_table.as_ref(), v.spec.tuning.key) {
            (Some(t), Some(row)) => t
                .scale(row, key.unwrap_or(any))
                .or_else(|| t.scale(row, any)),
            _ => None,
        }
        .unwrap_or(0.0)
    }

    /// Vehicles running into the world: each of `vehicles` whose body
    /// has met a static since the last tick (the terrain, a rock, a wall,
    /// a building) takes the crash's damage as one meeting another
    /// vehicle does ([`Combat::vehicle_crashes`]): the crash's size from
    /// its mass and the static's (a fixed one counts as
    /// [`m2_engine::durability::FIXED_MASS`]) and the closing speed along
    /// the contact, then the damage table's cell for its own
    /// `ModifierKey` (row) against the static's key (column, from
    /// `key_of`: `Terrain` for the ground, else its template's
    /// `ModifierKey`; none counts as `Any`). Answers each crash that
    /// passed the floor: the vehicle, what it met, the closing speed and
    /// the damage (0 where the cell gave none past 1).
    ///
    /// From the 360 code: the collision event (0x82162BB8 -> 0x82163B80)
    /// keeps each side's key from 0x82398D48 (the part it was struck on,
    /// up its nodes to the whole's, 0x82398B18), and 0x19FC10AC
    /// (`Terrain`) for a body of kind 13, the ground; 0x8228B5F0 drops it
    /// under the floor and passes it to 0x82287CF8, which damages each
    /// side by the cell (0x823987D0) of its own key's row and the other
    /// side's column, times a hundredth of the size, where that is over
    /// 1. A key the table lacks finds its first row or column (`Any`).
    pub fn world_crashes(
        &mut self,
        physics: &mut Physics,
        vehicles: &mut [ParkedVehicle],
        key_of: impl Fn(m2_engine::StaticKey) -> Option<u32>,
    ) -> Vec<(usize, m2_engine::StaticKey, f32, f32)> {
        use m2_engine::durability as d;
        let mut now = std::collections::HashSet::new();
        let mut met = Vec::new();
        for (i, v) in vehicles.iter().enumerate() {
            let Some(a) = v.id else { continue };
            if v.wrecked {
                continue;
            }
            for (key, at, normal, mass) in physics.vehicle_static_hits(a) {
                if now.insert((a, key)) && !self.bumping_statics.contains(&(a, key)) {
                    met.push((i, key, at, normal, mass));
                }
            }
        }
        self.bumping_statics = now;
        let mut out = Vec::new();
        for (i, key, at, normal, mass) in met {
            let Some(a) = vehicles[i].id else { continue };
            let closing = physics.vehicle_velocity_before(a).dot(normal).max(0.0);
            let cell = self.world_cell(&vehicles[i], key_of(key));
            self.contacts.push(Contact {
                vehicle: i,
                met: Met::Static(key),
                at,
                normal,
                closing,
                mass: vehicles[i].spec.mass + mass,
                damaging: cell > 0.0,
            });
            let scale = self.crash_scale.remove(&a).unwrap_or(1.0);
            let size = scale * d::crash_size(vehicles[i].spec.mass, mass, closing);
            if size < d::CRASH_FLOOR {
                continue;
            }
            self.crashes.push((at, size));
            let damage = d::crash_damage(size, cell);
            if damage > 0.0 {
                let v = &mut vehicles[i];
                if let Some(body) = physics.vehicle_transform(a) {
                    v.hit_parts(body, at, damage);
                }
                self.blame = if self.driven == Some(i) {
                    Blame::Hers
                } else {
                    Blame::NotHers
                };
                self.hurt_vehicle(physics, v, i, damage);
                self.blame = Blame::Hers;
            }
            out.push((i, key, closing, damage));
        }
        out
    }

    /// A winch let go of vehicle `id`: its next collision event, met
    /// with another vehicle or the world, is
    /// [`m2_engine::winch::DROP_CRASH_SCALE`] times as big, once (from the
    /// 360 code: 0x82195FF8 sets property 0x2006 on a kind-2 cargo,
    /// 0x82162BB8 takes it). Open: the helicopter's vtable +0x30 check
    /// that gates it in 0x82195FF8 is taken as always passing (invented).
    pub fn mark_dropped(&mut self, id: VehicleId) {
        self.crash_scale
            .insert(id, m2_engine::winch::DROP_CRASH_SCALE);
    }

    /// Vehicle `i`, `v`, takes `damage`: wrecked once it has taken its
    /// health.
    fn hurt_vehicle(
        &mut self,
        physics: &mut Physics,
        v: &mut ParkedVehicle,
        i: usize,
        damage: f32,
    ) {
        // Held invincible it takes nothing (0x822889F8).
        if v.wrecked || self.hijack_vehicle == Some(i) {
            return;
        }
        // Where another's strike has to do with it, a hit it takes nothing
        // of doesn't change whose it is.
        let harmless =
            |id| damage <= 0.0 && (self.others_strike || self.struck_by_others.contains(&id));
        if let Some(id) = v.id.filter(|&id| !harmless(id)) {
            if self.others_strike {
                self.struck_by_others.insert(id);
            } else if self.blame != Blame::Keep {
                self.struck_by_others.remove(&id);
            }
            match self.blame {
                Blame::Hers => {
                    self.hurt_by_her.insert(id);
                }
                Blame::NotHers => {
                    self.hurt_by_her.remove(&id);
                }
                Blame::Keep => {}
            }
        }
        // Unkillable: never past its health less the floor (0x822889F8).
        let damage = if v.guid.is_some_and(|g| self.unkillable.contains(&g)) {
            damage.min((v.most_health() - crate::npc::UNKILLABLE_FLOOR - v.damage).max(0.0))
        } else {
            damage
        };
        v.damage += damage;
        v.hit += damage / v.most_health().max(1e-3);
        if v.damage >= v.most_health() {
            self.wreck(physics, v, i);
        }
    }

    /// What a hit of `DamageKey` `key` at `at` (world) does to vehicle `v`
    /// (its place `body`), times its usual: where it strikes a part with a
    /// `ModifierKey` of its own (a tank's weak point), the damage table's
    /// [`weak_point`](DamageTable::weak_point) scale, else 1.
    fn weak_point(&self, v: &ParkedVehicle, body: Mat4, at: Vec3, key: Option<u32>) -> f32 {
        let (Some(table), Some(key), Some(whole)) =
            (self.damage_table.as_ref(), key, v.spec.tuning.key)
        else {
            return 1.0;
        };
        v.struck_key(body, at)
            .and_then(|part| table.weak_point(whole, part, key))
            .unwrap_or(1.0)
    }

    /// A round from `from` along `dir` that struck something solid `t`
    /// metres on: a vehicle (not `own`) takes `damage`.
    fn round_on_vehicle(
        &mut self,
        f: &mut Field<'_>,
        (from, dir, t): (Vec3, Vec3, f32),
        (damage, round): (f32, Round),
        own: Option<VehicleId>,
    ) {
        let Some((_, Some(id))) = f.physics.cast_ray_vehicle(from, dir, t + 0.05, own) else {
            return;
        };
        if let Some(i) = f.vehicles.iter().position(|v| v.id == Some(id)) {
            let body = f.physics.vehicle_transform(id);
            let key = m2_assets::name_hash(match round {
                Round::Bullet => "Bullet",
                Round::BulletLarge => "BulletLarge",
            });
            let v = &mut f.vehicles[i];
            let at = from + dir * t;
            let mut scale = v.spec.tuning.rounds.map_or(0.0, |r| match round {
                Round::Bullet => r.bullet,
                Round::BulletLarge => r.bullet_large,
            });
            // A part with a key of its own (a helicopter's weak point)
            // takes its own row's scale.
            if let (Some(body), Some(table)) = (body, self.damage_table.as_ref())
                && let Some(part) = v.struck_key(body, at)
                && let Some(own) = table.scale(part, key)
            {
                scale = own;
            }
            self.hit_events.push(Hit {
                at,
                round: self.firing,
                kind: key,
                struck: Struck::Vehicle(i),
                cell: Some(scale),
            });
            if damage * scale > 0.0 {
                // The part it struck takes it as the whole does: the
                // 360 posts one damage message, the table's cell already
                // applied, naming the node struck (0x8228BFA8, 0x82287CF8).
                if let Some(body) = body {
                    v.hit_parts(body, at, damage * scale);
                }
                self.hurt_vehicle(f.physics, v, i, damage * scale);
            }
        }
    }

    /// Fires template round `ammo` from `from` at `to`, as a vehicle's gun
    /// fires one (flying at its `Velocity`; its blast, if any, where it
    /// lands): `--no-blast-check`'s.
    pub fn fire_round(&mut self, from: Vec3, to: Vec3, ammo: &m2_engine::weapons::Ammo) {
        let aim = (to - from).normalize_or(Vec3::Z);
        self.projectiles.push(Projectile::Rocket {
            at: from,
            velocity: aim * ammo.velocity.max(1.0),
            flown: 0.0,
            shell: true,
            model: ammo.model,
            owner: None,
            fired_by: None,
            blast: ammo.burst(),
            direct: ammo.own_damage(false),
            homing: None,
            key: ammo.key,
            army: false,
            round: None,
            gravity: ammo.gravity,
            noise: ammo.noise,
            wobble: None,
            look: None,
        });
    }

    /// A round with no blast strikes what it hit with its own `Damage`, as
    /// a gun's round does: a person by their row of the damage table for
    /// its key, a vehicle by its rounds' scale, the world's props and
    /// explosives as her rifle's rounds do. Nothing else is touched: no
    /// `Explosive` is reached from it, so the 360 makes no area damage
    /// (0x82291440 is made only for an `Explosive`).
    fn round_strikes(&mut self, f: &mut Field<'_>, hit: DirectHit) {
        let DirectHit {
            from,
            dir,
            d,
            who,
            damage,
            key,
            owner,
            army,
        } = hit;
        let at = from + dir * d;
        match who {
            Some(i) => {
                let hers: Vec<_> = f.people.npcs.iter().map(crate::npc::Npc::account).collect();
                let killed = self.round_on_person(
                    f.people,
                    i,
                    (damage, 1.0),
                    key,
                    dir * SHOT_PUSH,
                    Some(at),
                );
                if army {
                    for (n, was) in f.people.npcs.iter_mut().zip(hers) {
                        n.not_hers(was);
                    }
                } else if killed {
                    self.remarks.push(Remark::Kill(Vec::new()));
                }
            }
            None => {
                let round = if key == Some(m2_assets::name_hash("BulletLarge")) {
                    Round::BulletLarge
                } else {
                    Round::Bullet
                };
                if army {
                    self.blame = Blame::NotHers;
                }
                self.round_on_vehicle(f, (from, dir, d), (damage, round), owner);
                self.blame = Blame::Hers;
                let on_props = RIFLE_DAMAGE * damage / CARBINE_ROUND;
                self.hit_explosives_in(f.explosives, at, on_props);
                let struck = self.strike_world(f.physics, from, dir, d);
                self.struck.push(Strike {
                    at,
                    damage: on_props,
                    key: struck,
                    round: damage,
                    kind: round_kind(key),
                    hers: !army,
                });
            }
        }
    }

    /// A rocket with a blast striking what its line met, before its blast:
    /// its own `Damage` goes to that one thing, by its row of the damage
    /// table for the rocket's key (`Rocket`). A person takes their cell
    /// ([`on_person`](Self::on_person): `Human` 2, PC data), a vehicle its
    /// row's cell ([`blast_cell`]: a `Tank` 0.2, a `Car` 1), the world's
    /// objects theirs ([`rocket_strikes_world`](Self::rocket_strikes_world)).
    ///
    /// From the 360 code: the projectile's hit (0x82296940) posts this one
    /// damage message to the object its ray struck (0x8228D270), whether
    /// or not an `Explosive` bursts after it. A soldier's isn't to her
    /// account.
    fn rocket_strikes(&mut self, f: &mut Field<'_>, hit: DirectHit) {
        let DirectHit {
            from,
            dir,
            d,
            who,
            damage,
            key,
            owner,
            army,
        } = hit;
        let at = from + dir * d;
        if let Some(i) = who {
            let hers: Vec<_> = f.people.npcs.iter().map(crate::npc::Npc::account).collect();
            let killed =
                self.round_on_person(f.people, i, (damage, 1.0), key, Vec3::ZERO, Some(at));
            if army {
                for (n, was) in f.people.npcs.iter_mut().zip(hers) {
                    n.not_hers(was);
                }
            } else if killed {
                self.remarks.push(Remark::Kill(Vec::new()));
            }
            return;
        }
        if let Some((_, Some(id))) = f.physics.cast_ray_vehicle(from, dir, d + 0.05, owner)
            && let Some(i) = f.vehicles.iter().position(|v| v.id == Some(id))
        {
            let v = &mut f.vehicles[i];
            let cell = blast_cell(self.damage_table.as_ref(), v, key);
            self.hit_events.push(Hit {
                at,
                round: self.firing,
                kind: key.unwrap_or(0),
                struck: Struck::Vehicle(i),
                cell: Some(cell),
            });
            if damage * cell > 0.0 {
                if let Some(body) = f.physics.vehicle_transform(id) {
                    v.hit_parts(body, at, damage * cell);
                }
                self.hurt_vehicle(f.physics, v, i, damage * cell);
            }
            return;
        }
        self.rocket_strikes_world(f.physics, (from, dir, d), (damage, army), key);
    }

    /// A rocket with a blast that struck the world `d` metres along `dir`
    /// from `from`: its own `Damage` goes to the object its line struck,
    /// by that object's row of the damage table for its key (`Rocket`),
    /// before its blast.
    ///
    /// From the 360 code: the projectile's hit (0x82296940, from its step
    /// 0x82297230) posts one damage message to the object its ray struck,
    /// naming the node, its `Damage` from its ammo record (0x83652974),
    /// through 0x8228D270, whether or not an `Explosive` bursts after it.
    /// The port had stood in a 0.5 m sphere about the burst (invented).
    fn rocket_strikes_world(
        &mut self,
        physics: &Physics,
        (from, dir, d): (Vec3, Vec3, f32),
        (damage, army): (f32, bool),
        key: Option<u32>,
    ) {
        let struck = physics
            .cast_ray_surface(from, dir, d + 0.05)
            .and_then(|(_, _, key, _)| key);
        if struck.is_none() {
            return;
        }
        self.struck.push(Strike {
            at: from + dir * d,
            damage: 0.0,
            key: struck,
            round: damage,
            kind: key.unwrap_or(0),
            hers: !army,
        });
    }

    /// A round landing at `at` hurts the explosive it hits, as its row of
    /// the damage table takes a `Bullet` ([`Explosive::take`]).
    fn hit_explosives_in(&mut self, explosives: &mut [Explosive], at: Vec3, damage: f32) {
        for e in explosives.iter_mut() {
            if !e.gone && e.at.distance(at) < e.size + HIT_SLACK {
                let hit = damage * self.on_explosive(e, None);
                self.wear_explosive(e, hit);
            }
        }
    }

    /// A blast at `at` reaching `radius` metres wears down the explosives
    /// it reaches by `damage` (of the distance to its side, metres) times
    /// what each one's row takes of kind `key`.
    ///
    /// With `rays` (the blast's `Detail`, as it is for people), it casts
    /// them at each explosive's box first (0x82291B88's second loop takes
    /// every body of a hurt type, a prop among them) and hurts by the
    /// share that get through, a ray that meets the explosive's own shape
    /// being clear (0x82292778). Inferred: its box is its middle with
    /// `size` each way.
    fn blast_explosives(
        &mut self,
        (explosives, physics): (&mut [Explosive], &Physics),
        at: Vec3,
        radius: f32,
        damage: impl Fn(f32) -> f32,
        (key, rays): (Option<u32>, Option<m2_engine::blast_cover::Rays>),
    ) {
        for e in explosives.iter_mut() {
            let d = (e.at.distance(at) - e.size).max(0.0);
            if e.gone || d >= radius {
                continue;
            }
            let share = rays.map_or(1.0, |mode| {
                let half = Vec3::splat(e.size.max(0.1));
                let own = e
                    .entity
                    .map_or(StaticKey::Object(e.object), StaticKey::Entity);
                let clear: Vec<bool> =
                    m2_engine::blast_cover::box_rays(mode, at, e.at - half, e.at + half)
                        .into_iter()
                        .map(|(from, to)| {
                            let way = to - from;
                            let len = way.length();
                            len < 1e-3
                                || match physics.cast_ray_keyed(from, way / len, len) {
                                    None => true,
                                    Some((_, _, hit)) => hit == Some(own),
                                }
                        })
                        .collect();
                m2_engine::blast_cover::share(mode, &clear)
            });
            if share > 0.0 {
                let hit = damage(d) * self.on_explosive(e, key) * share;
                self.wear_explosive(e, hit);
            }
        }
    }

    /// What explosive `e` takes of damage of kind `key` (a round without
    /// one is a `Bullet`): its row's cell; all of it without a row.
    fn on_explosive(&self, e: &Explosive, key: Option<u32>) -> f32 {
        let key = key
            .filter(|&k| k != 0)
            .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        match (e.row, self.damage_table.as_ref()) {
            (Some(row), Some(t)) => t.scale(row, key).unwrap_or(1.0),
            _ => 1.0,
        }
    }

    /// `e` takes `hit`: destroyed, its blast goes off where it stood;
    /// come to its damaged health, its model's `DamageState` starts what
    /// it shows (the fuel tanks' fire jets).
    fn wear_explosive(&mut self, e: &mut Explosive, hit: f32) {
        // A hit it takes nothing of doesn't change whose it is.
        if hit > 0.0 && !e.gone {
            e.by_another = self.others_strike;
        }
        let was_burning = e.burning.is_some();
        if e.take(hit) {
            self.go_off(e);
            return;
        }
        if !was_burning && let (Some(b), Some(_)) = (e.burn, e.burning) {
            eprintln!(
                "explosive {}: caught alight at {:.0} health, burns out in {:.1} s",
                e.object,
                e.hp,
                b.seconds_to_burn_out(e.hp)
            );
        }
        self.damage_state(e);
    }

    /// Enters `e`'s model's `DamageState` if it has just come to its
    /// damaged health.
    fn damage_state(&mut self, e: &mut Explosive) {
        if e.newly_damaged() && e.entity.is_none() {
            self.explosive_states.push((e.object, StateFx::DAMAGE));
        }
    }

    /// Destroyed explosive `e`'s blast goes off at once (next step: the
    /// blast it leaves wears down those around it in turn), and its
    /// model's `CollapseState` starts what it shows (the huge explosion,
    /// its smoke, the collapse's bits), each for as long as its template
    /// says.
    fn go_off(&mut self, e: &Explosive) {
        match e.entity {
            Some(g) => eprintln!("explosive {g:#x} (the scripts'): destroyed, its blast goes off"),
            None => eprintln!("explosive {}: destroyed, its blast goes off", e.object),
        }
        self.fuses.push((e.at, 0.0, e.blast, !e.by_another));
        // The island's own model's states; a scripts' prop shows its
        // wreck as the scripts are told ([`crate::mission`]).
        if e.entity.is_none() {
            self.explosive_states.push((e.object, StateFx::COLLAPSE));
        }
    }

    /// Where in the world what she lets go of leaves from, as she is
    /// posed now: the attach point `held` sits on (her left hand's for an
    /// item whose `bCook` puts it there, [`HeldItem`]), else her right
    /// hand's grip (the hand's attach point in the palm). `None` without
    /// a model.
    ///
    /// From the 360 code: the throw (`Weapon_Fire` 0x82284678) lets go of
    /// the object `Thrown_SpawnInHand` (0x8227F1C8) attached to that point,
    /// so it leaves from the hand it was in.
    fn hand_of(f: &Field<'_>, held: Option<HeldItem>) -> Option<Vec3> {
        let (_, rig) = f.player.model.as_ref()?;
        let node = match held {
            Some(HeldItem { left: true, .. }) => left_attach(&rig.skeleton),
            _ => None,
        }
        .or(f.arsenal.attach)
        .or_else(|| right_attach(&rig.skeleton))
        .or_else(|| rig.rifle_hand())?;
        let (nodes, _) = rig.posed();
        let at = nodes.get(node)?.w_axis.truncate();
        Some(f.player.model_matrix().transform_point3(at))
    }

    /// Which of her hands' attach points is the higher as she is posed
    /// now (`Some(true)`: the left), for the throw's check line.
    fn raised_hand(f: &Field<'_>) -> Option<bool> {
        let (_, rig) = f.player.model.as_ref()?;
        let (nodes, _) = rig.posed();
        let y = |n: Option<usize>| Some(nodes.get(n?)?.w_axis.y);
        let (l, r) = (
            y(left_attach(&rig.skeleton))?,
            y(right_attach(&rig.skeleton))?,
        );
        Some(l > r)
    }

    /// Where her two hands' attach points are as she is posed now, in her
    /// body's space (metres; y up), for the log: which hand is raised and
    /// forward as a throw lets go.
    fn hands_line(f: &Field<'_>) -> String {
        let Some((_, rig)) = f.player.model.as_ref() else {
            return "no body".into();
        };
        let (nodes, _) = rig.posed();
        let at = |n: Option<usize>| n.and_then(|n| nodes.get(n)).map(|m| m.w_axis.truncate());
        let (l, r) = (
            at(left_attach(&rig.skeleton)),
            at(right_attach(&rig.skeleton)),
        );
        format!("hands: left {l:.2?}, right {r:.2?}")
    }

    /// As the 360 starts a bash (0x8222A828, [`m2_engine::melee`]): she
    /// turns to the likeliest person within 2 m, then the blow goes low if
    /// something is in the low box ahead of her and nothing in the high
    /// one. People are tested against the boxes; the world (a crate on the
    /// ground) still by the alpha's rays at knee and chest height, standing
    /// in for the boxes' object query.
    fn low_blow(f: &mut Field<'_>) -> bool {
        use m2_engine::melee::{self, Relation};
        let feet = f.player.character.position;
        let people = &*f.people;
        let target = people
            .npcs
            .iter()
            .filter(|n| n.alive && n.character.position.distance(feet) <= melee::TARGET_RADIUS)
            .map(|n| {
                let flat = (n.character.position - feet).with_y(0.0).length();
                let enemy = n.alert || n.faction.is_some_and(|x| people.fights_for(x));
                let rel = if enemy {
                    Relation::Enemy
                } else {
                    Relation::Neutral
                };
                (melee::target_score(flat, false, rel), n.character.position)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(yaw) = target.and_then(|(_, at)| melee::yaw_to(feet, at)) {
            f.player.facing = yaw;
        }
        let facing = f.player.facing;
        let ahead = Vec3::new(facing.sin(), 0.0, facing.cos());
        let in_box = |b: &melee::BashBox| {
            f.people.npcs.iter().filter(|n| n.alive).any(|n| {
                let (at, r) = (n.character.position, n.character.radius);
                melee::reaches(b, feet, facing, at, r, body_height(n))
            }) || f
                .physics
                .cast_ray(feet + Vec3::Y * b.middle.y, ahead, box_reach(b))
                .is_some()
        };
        let (high, low) = (in_box(&melee::HIGH), in_box(&melee::LOW));
        melee::goes_low(high, low)
    }

    /// Her blow, high or low, the way she faces: it hurts and shoves those
    /// within reach ahead of her and strikes what of the world's it meets
    /// (a supply crate breaks open), and rights an overturned vehicle
    /// there.
    fn bash(&mut self, f: &mut Field<'_>, low: bool) {
        use m2_engine::melee;
        let feet = f.player.character.position;
        let facing = f.player.facing;
        let ahead = Vec3::new(facing.sin(), 0.0, facing.cos());
        let reach = if low { melee::LOW } else { melee::HIGH };
        let from = feet + Vec3::Y * reach.middle.y;
        // The shove pushes from her position raised by the box's height.
        let pushed_from = feet + Vec3::Y * reach.push_height;
        let mut landed = 0;
        let set = self.held_sound_set();
        let blow = |struck| Blow {
            at: feet + Vec3::Y,
            set,
            struck,
        };
        for (i, n) in f.people.npcs.iter_mut().enumerate() {
            if !n.alive {
                continue;
            }
            let at = n.character.position;
            let tall = body_height(n);
            if !melee::reaches(&reach, feet, facing, at, n.character.radius, tall) {
                continue;
            }
            let to = at + Vec3::Y * reach.push_height;
            let push = melee::shove(low, pushed_from, to, BODY_MASS);
            // The damage table's cell for their row and `MeleeBash`: a
            // thousand for a `Human` or `HumanArmor` (one blow fells any
            // soldier), nothing for the bosses and targets (`cab45462`:
            // Carmona, Blanco, Peng).
            // Without the table, the alpha's own blow (invented).
            let cell = self.on_person(n, Some(m2_assets::name_hash("MeleeBash")));
            let taken = if self.damage_table.is_some() {
                cell
            } else {
                BASH_DAMAGE * cell
            };
            let soldier = n.soldier;
            n.how = crate::npc::How::Blow;
            if n.hurt(taken, push) && soldier {
                self.remarks.push(Remark::Kill(crate::npc::victim_words(n)));
            }
            // Still alive: felled for the 360's knockdown time, spread by
            // a draw of the engine's generator (0x82423848 draws
            // 0x8215E260's stream 1 once a blow).
            let r = self.knock_rng.unit();
            let seconds = melee::knockdown_seconds(melee::KNOCKDOWN_SECONDS, false, r);
            n.knock_down_for(seconds, push);
            self.hits += 1;
            landed += 1;
            self.blows.push(blow(Struck::Person(i)));
        }
        eprintln!(
            "bash: {} blow lands on {landed} ({})",
            if low { "low" } else { "high" },
            if landed > 0 { "shake 0.12" } else { "no shake" }
        );
        // A vehicle on its side or roof in front of her: the blow rights it
        // (from the owner's play of the game; nothing in the data says so).
        for v in f
            .vehicles
            .iter()
            .filter(|v| !v.wrecked && f.player.driving.is_none())
        {
            let Some(id) = v.id else { continue };
            let Some(m) = f.physics.vehicle_transform(id) else {
                continue;
            };
            let (lo, hi) = v.model.bounds;
            let middle = m.transform_point3((lo + hi) * 0.5);
            let up = m.transform_vector3(Vec3::Y).normalize_or_zero();
            if within_bash(&reach, feet, facing, middle, (hi - lo).max_element() * 0.5)
                && overturned(up)
            {
                f.physics.right_vehicle(id);
                eprintln!("bash: she rights {} (up {:.2})", v.spec.label, up.y);
                break;
            }
        }
        if let Some((t, _, key)) = f.physics.cast_ray_keyed(from, ahead, box_reach(&reach)) {
            // Heard as what it met: a vehicle, or a static.
            let vehicle = f
                .physics
                .cast_ray_vehicle(from, ahead, box_reach(&reach), None)
                .and_then(|(_, id)| id)
                .and_then(|id| f.vehicles.iter().position(|v| v.id == Some(id)));
            self.blows.push(blow(
                vehicle.map_or(Struck::Static(key, 0), Struck::Vehicle),
            ));
            self.struck.push(Strike {
                at: from + ahead * t,
                damage: BASH_BREAK,
                key,
                // The blow's damage is the cell itself (0x8222B2E8 reads
                // the target's `MeleeBash` cell, 0x823987D0, and deals
                // that): one of the cell.
                round: MELEE_ROUND,
                kind: m2_assets::name_hash("MeleeBash"),
                hers: true,
            });
        }
    }

    /// Sets off something that blows up where it stood, at `at`, with the
    /// blast its template leaves (`blast`; none: the old blast): a state
    /// layer's explosive barrel worn down
    /// ([`crate::destruct::Destruction::set_off`]). It goes off at once
    /// (`SpawnOnDeath` has no delay), as the island's explosives do.
    pub fn set_off(&mut self, at: Vec3, blast: Option<Blast>) {
        self.fuses.push((at, 0.0, blast, true));
    }

    /// [`set_off`](Self::set_off) `after` seconds: what a blast's timer
    /// sets off where it went off (its `TriggerOnTimer` and
    /// `TimerResponse`, 0x8227ED30: the satellite bomb's final strike).
    /// `hers`: whether it is held against her, as what set it off is.
    pub fn set_off_after(&mut self, at: Vec3, after: f32, blast: Option<Blast>, hers: bool) {
        self.fuses.push((at, after, blast, hers));
    }

    /// From here to [`hers_again`](Self::hers_again) the harm dealt is a
    /// strike's that is not hers ([`crate::strikes::Strikes::hers`]): none
    /// of it is held against her. Nor is what it sets off (inferred: the
    /// 360 picks who did each hit anew, 0x822F1FB0, and for a blast keeps
    /// no culprit for what its victim sets off). Gives what of the people's
    /// hurts was hers.
    pub fn by_another(&mut self, f: &Field<'_>) -> Vec<crate::npc::Account> {
        self.blame = Blame::NotHers;
        self.others_strike = true;
        self.others_from = self.game_fx.len();
        f.people.npcs.iter().map(crate::npc::Npc::account).collect()
    }

    /// The end of what [`by_another`](Self::by_another) began, with what it
    /// gave (`None`: nothing was begun).
    pub fn hers_again(&mut self, f: &mut Field<'_>, was: Option<Vec<crate::npc::Account>>) {
        let Some(was) = was else { return };
        self.blame = Blame::Hers;
        self.others_strike = false;
        self.others_fx_from(self.others_from);
        for (n, was) in f.people.npcs.iter_mut().zip(was) {
            n.not_hers(was);
        }
    }

    /// A round of her rifle's landing at `at` on `key`, as a shot of hers
    /// strikes the world (the props check's).
    pub fn rifle_strike(&self, at: Vec3, key: Option<StaticKey>) -> Strike {
        Strike {
            at,
            damage: RIFLE_DAMAGE * self.rifle.damage / CARBINE_ROUND,
            key,
            round: self.rifle.damage,
            kind: round_kind(self.rifle.ammo.and_then(|a| a.key)),
            hers: true,
        }
    }

    /// Whether a grenade is in her hand: she is throwing and hasn't let
    /// go yet.
    pub fn grenade_in_hand(&self) -> bool {
        self.throw_in.is_some()
    }

    /// The explosive in her hand from her clip's `createexplosiveprop`
    /// until it goes ([`HeldItem`]).
    pub fn held_item(&self) -> Option<HeldItem> {
        self.held_item
    }

    /// Takes the explosive she is throwing from her stock, if not yet.
    ///
    /// From the 360 code: `Thrown_SpawnInHand` (0x8227F1C8) takes one from
    /// the weapon's count (+0x24) as it spawns the item in her hand; a
    /// throw let go of before then takes none.
    fn take_due_ammo(&mut self) {
        if std::mem::take(&mut self.ammo_due) {
            let n = self.explosives_mut(self.explosive);
            *n = n.saturating_sub(1);
        }
    }

    /// The model of the detonator she holds up in her left hand while she
    /// sets the C4 off (`TriggerDetonator`), if her C4 has one.
    ///
    /// From the 360 code (`WeaponUser_OnState` 0x82280FF8): entering the
    /// action 0x0798A42D (`TriggerDetonator`), her detonator item (the
    /// inventory's kind-2 weapon) is shown (its renderable's +0x10 bit 1
    /// cleared) and attached to the left hand's attach point 0xFA761573
    /// by an identity offset (store 0x83656008).
    pub fn detonator_model(&self) -> Option<u32> {
        self.throwables.get(1)?.as_ref()?.detonator_model
    }

    /// Puts the explosive she throws now in her hand, if nothing is there
    /// yet, taking it from her stock ([`Self::item_to_hold`]).
    fn take_in_hand(&mut self) {
        if self.held_item.is_none() {
            self.held_item = self.item_to_hold();
            if self.held_item.is_some() {
                self.take_due_ammo();
            }
        }
    }

    /// Her throw clip has begun: the explosive goes at `release` seconds
    /// in, and is in her hand until then.
    ///
    /// Invented (the port's own): the 360 always plays the grab before the
    /// throw, and the grab's `createexplosiveprop` puts the item in her
    /// hand. Without her grab clip, or with its event missed, the item
    /// appears in her hand as the throw begins, on the attach point the
    /// grab would have put it on, so it is in the throwing hand from the
    /// wind-up and leaves from there (playtest 2026-12-16, #1558: her
    /// cocked hand was empty and the grenade appeared by her other hand).
    fn throw_started(&mut self, release: f32) {
        self.throw_in = Some(release);
        self.take_in_hand();
    }

    /// What `createexplosiveprop` puts in her hand: the explosive she
    /// throws now, or the smoke the scripts handed her.
    fn item_to_hold(&self) -> Option<HeldItem> {
        if self.throwing_designator {
            return self.smoke.as_ref().map(|s| s.item);
        }
        let t = self.throwables.get(self.explosive)?.as_ref()?;
        let what = if t.detonator.is_some() || t.planted.is_some() {
            Flying::Charge(t.ammo.model.or(t.model))
        } else {
            Flying::Grenade
        };
        Some(HeldItem { what, left: t.cook })
    }

    /// A grenade thrown towards the crosshair, from `hand` (else from
    /// in front of her head).
    fn throw(&mut self, f: &mut Field<'_>, hand: Option<Vec3>) {
        // What was in her hand is what goes (taken now if it never
        // appeared there).
        self.held_item = None;
        self.take_due_ammo();
        self.fired.grenades += 1;
        let (_, dir) = Self::aim_ray(f.player);
        let from = hand
            .unwrap_or_else(|| f.player.character.position + Vec3::Y * 1.6 + dir.with_y(0.0) * 0.4);
        if std::mem::take(&mut self.throwing_designator) {
            let velocity = (dir + Vec3::Y * 0.35).normalize_or(Vec3::Y) * THROW;
            self.thrown.push(Thrown {
                guid: None,
                at: from,
                velocity,
                age: 0.0,
                settled: false,
                smoke: self.smoke.as_ref().is_none_or(|s| s.name.contains("Smoke")),
                smoking: None,
            });
            return;
        }
        // Nothing of the kind to throw: nothing is thrown (the 360 throws
        // only a throwable's template).
        let Some(t) = self.throwables.get(self.explosive).cloned().flatten() else {
            return;
        };
        // Its template's throw: faster the higher it leaves (the grenade's
        // 9, 13 and 16 m/s at -45, 0 and 45 degrees), leaving `ThrowAngle`
        // above the aim.
        // From the 360 code (0x82432A78): the pitch it leaves at is her
        // aim's plus `ThrowAngle`, held to +-90, and its speed is read at
        // that pitch.
        let pitch = t.launch_pitch(dir.y.clamp(-1.0, 1.0).asin().to_degrees());
        let up = pitch.to_radians();
        let flat = dir.with_y(0.0).normalize_or(Vec3::Z);
        let velocity = (flat * up.cos() + Vec3::Y * up.sin()) * t.speed_at(pitch);
        let timer = t.ammo.timer.map(|(s, _)| s);
        if t.detonator.is_some() || t.planted.is_some() {
            self.charges_thrown += 1;
            self.projectiles.push(Projectile::Charge {
                id: self.charges_thrown,
                ammo: t.ammo.template,
                at: from,
                velocity,
                model: t.ammo.model.or(t.model),
                stuck: false,
                blast: t.ammo.burst(),
                timer: timer.unwrap_or(f32::INFINITY),
                mine: t.planted.map(|(planted, reach)| Mine {
                    arm: timer.unwrap_or(0.0),
                    reach,
                    life: planted.timer.map_or(f32::INFINITY, |(s, _)| s),
                    blast: planted.burst(),
                    planted: planted.template,
                }),
                fall: m2_engine::physics::thrown_gravity(t.gravity_scale),
            });
        } else {
            self.projectiles.push(Projectile::Grenade {
                at: from,
                velocity,
                fuse: timer.unwrap_or(FUSE),
                blast: t.ammo.burst(),
                army: false,
                fall: m2_engine::physics::thrown_gravity(t.gravity_scale),
            });
        }
    }

    /// The scripts put her weapons away (`Human.DisableWeapons`): from
    /// the 360 code (0x823252E0), her thrown choice is cleared (a
    /// designator held to throw, a throw under way) along with the
    /// weapons being stowed.
    pub fn put_weapons_away(&mut self) {
        self.to_throw = false;
        self.throwing_designator = false;
        self.grab_pending = false;
        self.throw_in = None;
        self.held_item = None;
        self.ammo_due = false;
    }

    /// Where a throw of hers stands, for the log ([`crate::hands`]).
    pub fn throw_state(&self) -> &'static str {
        match (self.grab_pending, self.throw_in.is_some()) {
            (true, _) if self.throwing_designator => "smoke in hand",
            (true, _) => "explosive in hand",
            (_, true) if self.throwing_designator => "throwing the smoke",
            (_, true) => "throwing",
            _ => "none",
        }
    }

    /// A fall, a jump or a landing begins with a throw or her detonator
    /// under way (the jump button does nothing while a grenade is in her
    /// hand, [`Player`]'s `takes_off`, so for that it is a fall): the
    /// explosive in her hand is gone, unthrown, whatever the button does
    /// after, and the charges are not set off. One that had appeared in her
    /// hand is spent; before that it costs nothing.
    ///
    /// From the 360 code: entering an action that allows no weapons
    /// (+0x1E, [`Trigger::in_action`]), `WeaponUser_OnState` (0x82280FF8)
    /// calls `Weapon_PutAway` (0x82282B48). For a thrown weapon that
    /// clears its ready bits (+0x2C, 0x80 and 0x40), without which letting
    /// go throws nothing (0x822832F8), and queues the item in her hand for
    /// removal (0x822567D0). Its count went down as it appeared
    /// (0x8227F1C8) and is not given back. The weapon in use (+0x20) is
    /// cleared too, which a clip's later `fireweapon` or `releasegrenade`
    /// would have fired (0x82280930), the detonator's as well. A smoke is
    /// given back all the same ([`Self::end_cut_throw`], invented).
    fn cut_in_hand(&mut self, player: &mut Player) {
        if self.grab_pending || self.throw_in.is_some() || self.detonate_pending {
            eprintln!(
                "combat: off her feet, cut: {}{}",
                self.throw_state(),
                if self.detonate_pending {
                    ", the detonator"
                } else {
                    ""
                }
            );
        }
        self.grab_pending = false;
        self.throw_in = None;
        self.detonate_pending = false;
        player.grabbing = None;
        player.throwing = None;
        player.detonating = None;
    }

    /// Ends what is left of a throw cut short: her clips stopped under it
    /// (into the water or a vehicle, knocked down, a new body), or ended
    /// without letting go. Nothing of it is left to hold her pose or to go
    /// into her next throw.
    ///
    /// Invented: a smoke cut short is hers to throw again, so the call the
    /// scripts wait on can still be marked. On the 360 it is an object in
    /// her inventory (0x82290898) whose count is taken as it appears in her
    /// hand (0x8227F1C8), so one that had appeared would be spent.
    /// Leaving the grab or the throw for a state that is neither lets the
    /// item go only from someone whose health is gone (0x82280FF8,
    /// 0x8227E758): not ported.
    fn end_cut_throw(&mut self, player: &mut Player, on_foot: bool) {
        if !on_foot || player.grabbing.is_none() {
            self.grab_pending = false;
        }
        // The hold is looped until this fight lets it go: with no grab of
        // its own left, nothing would.
        if !self.grab_pending {
            player.grabbing = None;
        }
        if self.throwing_designator && !self.grab_pending && self.throw_in.is_none() {
            self.throwing_designator = false;
            self.held_item = None;
            self.to_throw = self.smoke.is_some();
            eprintln!(
                "throw: cut short; the smoke is {}",
                if self.to_throw { "still hers" } else { "gone" }
            );
        }
    }

    /// How many of explosive `i` she has (0 grenades, 1 C4, 2 mines).
    fn explosives_mut(&mut self, i: usize) -> &mut u32 {
        match i {
            1 => &mut self.charges,
            2 => &mut self.mines,
            _ => &mut self.grenades,
        }
    }

    /// The most of explosive `i` she can have (its `MaxAmmoReserve`).
    fn most_explosives(&self, i: usize) -> u32 {
        match i {
            0 => MAX_GRENADES,
            _ => (self.throwables.get(i).and_then(Option::as_ref)).map_or(0, |t| t.max),
        }
    }

    /// Whether explosive `i` is among her weapons, with any left or none.
    ///
    /// Always for the grenades: a loadout without them has no way back to
    /// them here, as a grenade lying there is not taken up as the weapon
    /// it is (invented). One she has any of is hers, however she got it
    /// (the cheats).
    fn carries_thrown(&self, i: usize) -> bool {
        self.throwables.get(i).is_some_and(Option::is_some)
            && (i == 0 || self.carried[i - 1] || self.explosives(i) > 0)
    }

    /// Her weapons are now `names` (her template's, or the scripts'
    /// loadout): the C4 and the mines are hers if named, each a weapon in
    /// her list whatever its reserve.
    ///
    /// With none named, the grenades and C4 (invented, as is the carbine
    /// she then has: a loaded save has given an empty loadout, playtest
    /// 2026-12-24). Every hero's start and the sickbay's loadout have both.
    pub fn carry_thrown<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        let mut names = names.into_iter().peekable();
        if names.peek().is_none() {
            self.carried = CARRIED;
            return;
        }
        self.carried = [false; 2];
        for name in names {
            self.carried[0] |= name.eq_ignore_ascii_case("C4");
            self.carried[1] |= name.eq_ignore_ascii_case("Proximity Mine");
        }
    }

    /// The next thrown weapon she carries is the one she throws, with any
    /// left or none.
    ///
    /// Inferred from the 360 code: the secondary in use and the stowed one
    /// (inventory +0x04 and +0x10) are weapons, and none of the traced
    /// inventory moves reads a reserve; what is left counts only as one is
    /// taken in hand (`Thrown_SpawnInHand` 0x8227F1C8). The button's own
    /// code is not traced.
    fn next_explosive(&mut self) {
        let (n, at) = (self.throwables.len(), self.explosive);
        self.explosive = (1..=n)
            .map(|k| (at + k) % n)
            .find(|&i| self.carries_thrown(i))
            .unwrap_or(0);
    }

    /// How many of explosive `i` she has.
    fn explosives(&self, i: usize) -> u32 {
        match i {
            1 => self.charges,
            2 => self.mines,
            _ => self.grenades,
        }
    }

    /// The explosive she throws now: its name, and how many she has.
    pub fn explosive_left(&self) -> (&str, u32) {
        let n = self.explosives(self.explosive);
        let name = self
            .throwables
            .get(self.explosive)
            .and_then(Option::as_ref)
            .map_or("Grenade", |t| &t.name);
        (name, n)
    }

    /// What the HUD's explosives box shows: its name, how many, and its
    /// icon where it isn't the grenade's (its `WeaponUI` texture, as
    /// 0x8234F458 sends it). The smoke while it is hers to throw, else the
    /// explosive she throws now.
    ///
    /// From the 360 code: a designator is a temporary secondary weapon in
    /// the place of hers (`Weapon_AttachInHand` 0x82291020, list flag
    /// 0x40), and the box counts the secondary in use (`EvGuiAmmo_Test`
    /// 0x8234D030). As it appears in her hand it is taken from the count,
    /// as every thrown weapon is.
    pub fn explosive_shown(&self) -> (&str, u32, Option<u32>) {
        let throwing = self.throwing_designator && (self.grab_pending || self.throw_in.is_some());
        match &self.smoke {
            Some(s) if self.to_throw || throwing => {
                let left = s.rounds - u32::from(throwing && self.held_item.is_some()).min(s.rounds);
                (&s.name, left, s.icon)
            }
            _ => {
                let (name, n) = self.explosive_left();
                let icon = (self.throwables.get(self.explosive))
                    .filter(|_| self.explosive > 0)
                    .and_then(|t| t.as_ref()?.icon);
                (name, n, icon)
            }
        }
    }

    /// Hands her the game's thrown weapons, as their templates say: the
    /// grenade, C4 and the proximity mine, in that order.
    pub fn set_thrown(
        &mut self,
        grenade: Throwable,
        c4: Option<Throwable>,
        mine: Option<Throwable>,
    ) {
        self.throwables = vec![Some(grenade), c4, mine];
        self.explosive = 0;
    }

    /// Sets off every C4 charge she has thrown.
    fn detonate(&mut self, f: &mut Field<'_>) {
        let mut set_off = Vec::new();
        self.projectiles.retain(|p| match *p {
            Projectile::Charge {
                at,
                blast,
                mine: None,
                ..
            } => {
                set_off.push((at, blast));
                false
            }
            _ => true,
        });
        for (at, blast) in set_off {
            self.explode_blast(f, at, blast);
        }
    }

    /// Her rifle's round striking `t` along `dir` from `from`, `flown`
    /// metres from the muzzle: person `who`, else the world or a vehicle.
    /// Its `Damage` falls with the distance flown; to crates and explosive
    /// props, the alpha's own scale; to people, the damage table's cell
    /// for their `ModifierKey` and its `DamageKey`, against their
    /// template's `Health`.
    fn bullet_hit(
        &mut self,
        f: &mut Field<'_>,
        (from, dir, t): (Vec3, Vec3, f32),
        flown: f32,
        who: Option<usize>,
        shot: Shot,
    ) {
        self.firing = shot.firing;
        let damage = shot.ammo.map_or(shot.damage, |a| a.damage_at(flown));
        let on_props = RIFLE_DAMAGE * damage / CARBINE_ROUND;
        let at = from + dir * t;
        match who {
            None => {
                self.round_on_vehicle(f, (from, dir, t), (damage, shot.round), None);
                // It goes on into a car's riders (0x8228BFA8, 0x8228BD70).
                let (key, hero) = (
                    shot.ammo.and_then(|a| a.key),
                    shot.ammo.map_or(1.0, |a| a.hero),
                );
                self.round_into_riders(f, (from, dir, t), damage * hero, key);
                self.hit_explosives_in(f.explosives, at, on_props);
                let key = self.strike_world(f.physics, from, dir, t);
                self.struck.push(Strike {
                    at,
                    damage: on_props,
                    key,
                    round: damage,
                    kind: round_kind(shot.ammo.and_then(|a| a.key)),
                    hers: true,
                });
            }
            Some(i) => {
                // A thousand times past the head node (from the 360 code:
                // 0x8228BB90, 0x8228BFA8).
                let head = f.people.npcs[i].node_world(m2_engine::weapons::HEAD_NODE);
                let headshot = head.is_some_and(|p| m2_engine::weapons::headshot(at, dir, p));
                if headshot {
                    eprintln!("rifle: headshot on person {i} at {flown:.1} m");
                }
                let scale = if headshot {
                    m2_engine::weapons::HEADSHOT_SCALE
                } else {
                    1.0
                };
                let key = shot.ammo.and_then(|a| a.key);
                let hero = shot.ammo.map_or(1.0, |a| a.hero);
                if self.round_on_person(
                    f.people,
                    i,
                    (damage * scale, hero),
                    key,
                    dir * SHOT_PUSH,
                    Some(at),
                ) {
                    self.remarks.push(Remark::Kill(f.people.victim_words(i)));
                }
            }
        }
    }

    pub(crate) fn fly(&mut self, f: &mut Field<'_>, dt: f32) {
        let mut blasts: Vec<(Vec3, Option<Blast>, Option<u32>)> = Vec::new();
        // Rounds with no blast that struck something: what they struck
        // takes their own `Damage` ([`Combat::round_strikes`]).
        let mut strikes: Vec<DirectHit> = Vec::new();
        // Explosives alight burn on; one burnt out goes off.
        for i in 0..f.explosives.len() {
            if f.explosives[i].burn_on(dt) {
                let e = f.explosives[i];
                self.go_off(&e);
            } else {
                let mut e = f.explosives[i];
                self.damage_state(&mut e);
                f.explosives[i] = e;
            }
        }
        // Those of another's strike.
        let mut others = Vec::new();
        self.fuses.retain_mut(|(at, left, blast, hers)| {
            *left -= dt;
            if *left <= 0.0 {
                blasts.push((*at, *blast, None));
                if !*hers {
                    others.push(*at);
                }
            }
            *left > 0.0
        });
        let mut marks = Vec::new();
        for t in &mut self.thrown {
            let puffed = (t.age / MARKER_PUFF).floor();
            t.age += dt;
            if t.age >= MARKER_SMOKE.0 && (t.age / MARKER_PUFF).floor() > puffed {
                marks.push((t.at, t.smoke));
            }
            t.velocity.y -= m2_engine::physics::WORLD_GRAVITY * dt;
            let step = t.velocity * dt;
            if let Some((d, normal)) = f.physics.cast_ray(t.at, step, step.length()) {
                t.at += step.normalize_or_zero() * (d - 0.05).max(0.0);
                t.velocity = touch(t.velocity, normal);
                // Rolling to a stop.
                if t.velocity.length() < 0.5 {
                    t.velocity = Vec3::ZERO;
                }
            } else {
                t.at += step;
            }
        }
        // The spheres that stand in without the game's effects smoke from a
        // moment after it lands, a while.
        self.thrown.retain(|t| t.age < MARKER_SMOKE.1);
        for (at, smoke) in marks {
            self.effect(
                Effect::Smoke {
                    at: at + Vec3::Y * 0.5,
                    size: 1.5,
                },
                3.0,
            );
            if !smoke {
                self.hold_fx(fx::MARKER, at, place_key(1, at));
            }
        }
        let mut puffs = Vec::new();
        let mut bullets = Vec::new();
        // Her rounds that met an exposed rider first ([`exposed_rider_hit`]).
        let mut rider_hits = Vec::new();
        let exposed: Vec<RiderSpot> = self
            .rider_spots
            .iter()
            .filter(|r| r.exposed && r.hp > 0.0)
            .cloned()
            .collect();
        // Rockets with a blast that struck something: their own `Damage`
        // goes to what they struck ([`Combat::rocket_strikes`]).
        let mut rocket_hits = Vec::new();
        // Soldiers' rounds that landed, and where she is to them: unless
        // her seat shields her ([`Combat::seat_shields_her`]; shielded,
        // only what goes on into her car hits her).
        let mut landed = Vec::new();
        let shielded = self.seat_shields_her(f);
        let her = self.target(f.player, true).filter(|_| !shielded);
        // Where soldiers' rockets and grenades burst.
        let mut armies = Vec::new();
        let mut proximity_bursts = 0;
        // Where people and vehicles are, for mines.
        let near: Vec<Vec3> = f
            .people
            .npcs
            .iter()
            .filter(|n| n.alive)
            .map(|n| n.chest())
            .chain(
                f.vehicles
                    .iter()
                    .filter_map(|v| f.physics.vehicle_transform(v.id?))
                    .map(|m| m.w_axis.truncate()),
            )
            .collect();
        let scripted_mines = self.scripted_mines;
        let wires = self.wires.clone();
        let mut seed = self.seed;
        self.projectiles.retain_mut(|p| match p {
            Projectile::Rocket {
                at,
                velocity,
                flown,
                shell,
                owner,
                fired_by,
                blast,
                homing,
                key,
                army,
                round: _,
                direct,
                gravity,
                noise,
                wobble,
                model: _,
                look,
            } => {
                // Turning after the vehicle it locked on, no faster than its
                // turn rate; one gone, or too far off its nose, is lost and
                // it flies on straight ([`crate::homing::Homing::steer`]).
                // A TOW's goal is its wire's point; with none (its mount's
                // gone quiet) it flies on unsteered, as 0x82293280 does
                // when its weapon is gone.
                let wire = match homing {
                    Some(crate::homing::Homing {
                        target: Guide::Wire(k),
                        ..
                    }) => Some(wires.get(k).and_then(|w| w.point)),
                    _ => None,
                };
                if let Some(h) = homing.as_mut().filter(|_| wire != Some(None)) {
                    let goal = match h.target {
                        // A vehicle's: the middle of its box (0x822951B0:
                        // the box's min and max halved, through its matrix).
                        Guide::Vehicle(id) => {
                            let middle = f
                                .vehicles
                                .iter()
                                .find(|v| v.id == Some(id))
                                .map_or(Vec3::ZERO, |v| (v.spec.bounds.0 + v.spec.bounds.1) * 0.5);
                            f.physics
                                .vehicle_transform(id)
                                .map(|m| m.transform_point3(middle))
                        }
                        Guide::Wire(_) => wire.flatten(),
                    };
                    use crate::homing::Steer;
                    match goal.map_or(Steer::Lost, |g| h.steer(*at, *velocity, g, dt)) {
                        Steer::Fly(v) => *velocity = v,
                        Steer::Lost => {
                            eprintln!("homing: a missile lost its target");
                            *homing = None;
                        }
                        // Near enough its goal: it bursts where it is
                        // (0x82293280, its `HomingProjectile` +8). Its
                        // death (0x82289F40) spawns its `SpawnOnDeath` at
                        // its own matrix (0x823F8370, copied by
                        // 0x82856358 to the spawn 0x82409B38).
                        Steer::Burst => {
                            eprintln!(
                                "homing: a missile bursts within {:.1} m of its goal",
                                h.proximity
                            );
                            proximity_bursts += 1;
                            if *army {
                                armies.push(*at);
                            }
                            blasts.push((*at, *blast, *key));
                            return false;
                        }
                    }
                }
                // A round with a `FlightNoise` wobbles as it flies, its
                // wobble drawn at its first step (its firer's stance is
                // not passed: never crouched).
                if let (Some(n), None) = (*noise, &wobble) {
                    *wobble = Some(m2_engine::ordnance::Wobble::launch(
                        n,
                        *velocity,
                        false,
                        &mut || unit_random(&mut seed),
                    ));
                }
                let (next, bent) = match wobble {
                    Some(w) => m2_engine::ordnance::step_wobbling(
                        *at,
                        *velocity,
                        *gravity,
                        m2_engine::physics::WORLD_GRAVITY,
                        dt,
                        w,
                        &mut || unit_random(&mut seed),
                    ),
                    None => m2_engine::ordnance::step(
                        *at,
                        *velocity,
                        *gravity,
                        m2_engine::physics::WORLD_GRAVITY,
                        dt,
                    ),
                };
                let step = next - *at;
                let len = step.length();
                let skip =
                    fired_by.and_then(|s| f.people.npcs.iter().position(|n| n.spawn == Some(s)));
                let hit = cast_shot(f.physics, f.people, *at, step, len, skip, *owner);
                if let Some((d, who)) = hit {
                    let burst = *at + step.normalize_or_zero() * d;
                    if *army {
                        armies.push(burst);
                    }
                    let damage = direct.at(*flown + d);
                    if blast.is_some() && damage > 0.0 {
                        rocket_hits.push(DirectHit {
                            from: *at,
                            dir: step.normalize_or_zero(),
                            d,
                            who,
                            damage,
                            key: *key,
                            owner: *owner,
                            army: *army,
                        });
                    }
                    if blast.is_none() && damage > 0.0 {
                        strikes.push(DirectHit {
                            from: *at,
                            dir: step.normalize_or_zero(),
                            d,
                            who,
                            damage,
                            key: *key,
                            owner: *owner,
                            army: *army,
                        });
                    }
                    blasts.push((burst, *blast, *key));
                    return false;
                }
                if !*shell {
                    puffs.push((*at, *velocity, *look));
                }
                *at += step;
                *velocity = bent;
                *flown += len;
                // Out of the world: gone, without a burst (0x82295DF0).
                in_world(*at)
            }
            Projectile::Bullet {
                at,
                velocity,
                flown,
                shot,
            } => {
                let fall = shot.ammo.map_or(0.0, |a| a.gravity);
                // Flown by the ordnance step as every round is (0x82295DF0):
                // its speed kept, its path bent by the world's pull times
                // its `GravityScale`.
                let (next, bent) = m2_engine::ordnance::step(
                    *at,
                    *velocity,
                    fall,
                    m2_engine::physics::WORLD_GRAVITY,
                    dt,
                );
                let step = next - *at;
                *velocity = bent;
                let dir = step.normalize_or_zero();
                let len = step.length().min(round_reach(*at, dir)).max(0.0);
                let cast = cast_shot(f.physics, f.people, *at, dir, len, None, None);
                if let Some((rider, s)) =
                    exposed_rider_hit(&exposed, *at, dir, cast.map_or(len, |(d, _)| d))
                {
                    let spot = &exposed[rider];
                    let who = (spot.vehicle, spot.seat, spot.prop);
                    rider_hits.push((who, *flown + s, *shot));
                    return false;
                }
                if let Some((d, who)) = cast {
                    bullets.push((*at, dir, d, *flown + d, who, *shot));
                    return false;
                }
                *at += dir * len;
                *flown += len;
                // By its whole step, which was cut short at the world's edge:
                // it would lie there for good.
                // Gone out of the world ([`in_world`]), or in the sea
                // (0x82296940 strikes it).
                in_world(next) && !f.physics.sea_at(at.x, at.z).is_some_and(|w| at.y < w)
            }
            Projectile::Army {
                at,
                velocity,
                flown,
                round,
            } => {
                let fall = round.gun.map_or(0.0, |g| g.fall);
                // Flown by the ordnance step as every round is (0x82295DF0):
                // its speed kept, its path bent by the world's pull times
                // its `GravityScale`.
                let (next, bent) = m2_engine::ordnance::step(
                    *at,
                    *velocity,
                    fall,
                    m2_engine::physics::WORLD_GRAVITY,
                    dt,
                );
                let step = next - *at;
                *velocity = bent;
                let dir = step.normalize_or_zero();
                let len = step.length().min(round_reach(*at, dir)).max(0.0);
                let skip = round
                    .spawn
                    .and_then(|s| f.people.npcs.iter().position(|n| n.spawn == Some(s)));
                let hit = cast_shot(f.physics, f.people, *at, dir, len, skip, None);
                let passed = her
                    .filter(|_| round.at_her)
                    .and_then(|h| passes_her(*at, dir, len, hit.map(|h| h.0), h));
                if hit.is_some() || passed.is_some() {
                    // Struck beyond her, it counts within 2 m of her, as
                    // the hitscan round's line ran 2 m past its aim.
                    let hit = hit.filter(|h| passed.is_none_or(|(s, _)| h.0 < s + 2.0));
                    landed.push((*at, dir, hit, passed.map(|p| p.1), *round));
                    return false;
                }
                *at += dir * len;
                *flown += len;
                // By its whole step, which was cut short at the world's edge:
                // it would lie there for good.
                // Gone out of the world ([`in_world`]), or in the sea, as
                // hers: a soldier's round has no reach of its own either
                // (0x82296660).
                in_world(next) && !f.physics.sea_at(at.x, at.z).is_some_and(|w| at.y < w)
            }
            Projectile::Round {
                at,
                velocity,
                flown,
                blast,
                gravity,
                look,
            } => {
                if look.is_some() {
                    puffs.push((*at, *velocity, *look));
                }
                let (step, bent) = match *gravity {
                    Some(scale) => {
                        let (next, bent) = m2_engine::ordnance::step(
                            *at,
                            *velocity,
                            scale,
                            m2_engine::physics::WORLD_GRAVITY,
                            dt,
                        );
                        (next - *at, bent)
                    }
                    None => {
                        let mut v = *velocity;
                        v.y -= m2_engine::physics::WORLD_GRAVITY * dt;
                        (v * dt, v)
                    }
                };
                *velocity = bent;
                let len = step.length();
                if let Some((d, _)) = cast_shot(f.physics, f.people, *at, step, len, None, None) {
                    blasts.push((*at + step.normalize_or_zero() * d, *blast, None));
                    return false;
                }
                *at += step;
                *flown += len;
                // Into the sea: it bursts there. Out of the world: gone,
                // without a burst ([`in_world`]).
                if f.physics.sea_at(at.x, at.z).is_some_and(|w| at.y < w) {
                    blasts.push((*at, *blast, None));
                    return false;
                }
                in_world(*at)
            }
            Projectile::Charge {
                at,
                velocity,
                stuck,
                model: _,
                id: _,
                ammo: _,
                blast,
                timer,
                mine,
                fall,
            } => {
                if !*stuck {
                    velocity.y -= *fall * dt;
                    let step = *velocity * dt;
                    if let Some((d, _)) = f.physics.cast_ray(*at, step, step.length()) {
                        // It sticks (C4) or settles (a mine) where it lands.
                        *at += step.normalize_or_zero() * (d - 0.03).max(0.0);
                        *velocity = Vec3::ZERO;
                        *stuck = true;
                    } else {
                        *at += step;
                    }
                }
                *timer -= dt;
                match mine {
                    Some(m) => {
                        m.life -= dt;
                        let armed = *timer <= 0.0;
                        // Once armed it is the planted mine's script that
                        // sets it off ([`Combat::mines_planted`]).
                        if armed
                            && !scripted_mines
                            && near.iter().any(|p| p.distance(*at) < m.reach)
                        {
                            blasts.push((*at, m.blast, None));
                            return false;
                        }
                        // Its planted template's timer: it is gone, unexploded.
                        !(armed && m.life <= -m.arm)
                    }
                    None if *timer <= 0.0 => {
                        blasts.push((*at, *blast, None));
                        false
                    }
                    None => true,
                }
            }
            Projectile::Grenade {
                at,
                velocity,
                fuse,
                blast,
                army,
                fall,
            } => {
                velocity.y -= *fall * dt;
                let step = *velocity * dt;
                if let Some((d, normal)) = f.physics.cast_ray(*at, step, step.length()) {
                    *at += step.normalize_or_zero() * (d - 0.05).max(0.0);
                    *velocity = touch(*velocity, normal);
                } else {
                    *at += step;
                }
                *fuse -= dt;
                if *fuse <= 0.0 {
                    if *army {
                        armies.push(*at);
                    }
                    blasts.push((*at, *blast, None));
                    return false;
                }
                true
            }
        });
        self.seed = seed;
        self.homing_bursts += proximity_bursts;
        for (k, (at, velocity, look)) in puffs.into_iter().enumerate() {
            self.effect(Effect::Smoke { at, size: 0.4 }, 0.8);
            // A vehicle's rocket by its number, with its own template's
            // trail. A hand launcher's have no id: the k-th in flight (one
            // at a time, as a rule). Its smoke in the rocket's frame: the
            // trail's emitter points along -Z, out of the tail.
            let (template, key) = match look {
                Some(l) => (FxTemplate::Id(l.template), trail_key(l.id)),
                None => (
                    FxTemplate::Name(fx::ROCKET.to_owned()),
                    (2 << 32) | k as u64,
                ),
            };
            self.game_fx.push(GameFx {
                template,
                at,
                hold: Some(key),
                turn: fx_turn(velocity),
                owner: None,
                surface: None,
            });
        }
        for hit in strikes {
            self.round_strikes(f, hit);
        }
        for hit in rocket_hits {
            self.rocket_strikes(f, hit);
        }
        for (who, flown, shot) in rider_hits {
            let damage = shot.ammo.map_or(shot.damage, |a| a.damage_at(flown));
            let hero = shot.ammo.map_or(1.0, |a| a.hero);
            let round = shot
                .ammo
                .and_then(|a| a.key)
                .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
            if let Some(k) = self
                .rider_spots
                .iter()
                .position(|r| (r.vehicle, r.seat, r.prop) == who && r.hp > 0.0)
            {
                self.firing = shot.firing;
                self.hurt_rider(
                    k,
                    damage * hero,
                    round,
                    "strikes the exposed rider of vehicle",
                );
            }
        }
        for (from, dir, t, flown, who, shot) in bullets {
            self.bullet_hit(f, (from, dir, t), flown, who, shot);
        }
        for (at, dir, hit, passed, round) in landed {
            self.army_round_lands(f, round, (at, dir), hit, passed);
        }
        for (at, blast, key) in blasts {
            if others.contains(&at) {
                let was = self.by_another(f);
                self.explode_keyed(f, at, blast, key);
                self.hers_again(f, Some(was));
                continue;
            }
            // A soldier's blast isn't to her account.
            let army = armies.contains(&at);
            let hers: Vec<_> = f.people.npcs.iter().map(crate::npc::Npc::account).collect();
            if army {
                self.blame = Blame::NotHers;
            }
            self.explode_keyed(f, at, blast, key);
            self.blame = Blame::Hers;
            if army {
                for (n, was) in f.people.npcs.iter_mut().zip(hers) {
                    n.not_hers(was);
                }
            }
        }
    }

    /// A blast at `at`: fire and smoke, people killed or hurt, vehicles
    /// near it wrecked and thrown.
    /// A blast at `at` of `(radius, max_force)` on person `j`: the 360's
    /// push (0x8215CA38, [`m2_engine::ragdoll_launch::blast_impulse`]),
    /// given to them if their ragdoll runs within the blast's window
    /// ([`m2_engine::ragdoll_launch::Launch`], 0x8215C560). Their
    /// `ExplosionFudge` is 1: no human template has one.
    fn launch_person(
        &mut self,
        npcs: &mut [crate::npc::Npc],
        j: usize,
        at: Vec3,
        (radius, force): (f32, f32),
    ) {
        let impulse = m2_engine::ragdoll_launch::blast_impulse(
            at,
            npcs[j].character.position,
            radius,
            force,
            m2_engine::durability::LEAST_PUSH,
            1.0,
            [self.random(), self.random(), self.random()],
        );
        npcs[j].launch = Some(m2_engine::ragdoll_launch::Launch::new(&impulse, Vec3::Y));
    }

    /// A blast's fire, smoke and sound, `size` times a grenade's.
    fn burst(&mut self, at: Vec3, size: f32, of: Option<Blasted>) {
        self.went_off_as.push(of);
        self.blasts += 1;
        self.last_blast = Some(at);
        if self.others_strike {
            self.others_went_off.push(at);
        }
        self.went_off.push(at);
        self.sounds.push(Sound::Explosion { at, of });
        self.effect(
            Effect::Fire {
                at,
                size: 4.0 * size,
            },
            0.6,
        );
        for k in 0..6 {
            let a = k as f32 * std::f32::consts::TAU / 6.0;
            let off = Vec3::new(a.sin(), 0.5, a.cos()) * 1.5 * size;
            self.effect(
                Effect::Smoke {
                    at: at + off,
                    size: 2.5 * size,
                },
                2.5,
            );
        }
    }

    /// Of a round's or blast's `Damage` with `DamageKey` `key` (a round
    /// without one is a `Bullet`), what the game's damage table gives
    /// person `n`: the row of their template's `ModifierKey` (`Human`:
    /// `Bullet` 1, `BulletLarge` 1.5, `Explosion` 1; `HumanArmor`, the VZ
    /// heavies' and defenders': 0.25, 0.75, 0.5), the `Human` row for
    /// those whose template names none or whose key the table lacks.
    fn on_person(&self, n: &crate::npc::Npc, key: Option<u32>) -> f32 {
        let key = key
            .filter(|&k| k != 0)
            .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        let human = m2_assets::name_hash("Human");
        self.damage_table
            .as_ref()
            .and_then(|t| {
                t.scale(n.ai.modifier.unwrap_or(human), key)
                    .or_else(|| t.scale(human, key))
            })
            .unwrap_or(1.0)
    }

    /// Her round of `damage` (its `Damage` at that range) and `DamageKey`
    /// `key` striking person `j`, shoving the body `push` if it kills:
    /// they take what [`on_person`](Self::on_person) gives of it. True if
    /// it killed a soldier. `at` is where it struck them, where the shot
    /// knows: the hit a death's direction is read from
    /// ([`m2_engine::death`]).
    fn round_on_person(
        &mut self,
        people: &mut People,
        j: usize,
        (damage, hero): (f32, f32),
        key: Option<u32>,
        push: Vec3,
        at: Option<Vec3>,
    ) -> bool {
        let cell = self.on_person(&people.npcs[j], key);
        let taken = damage * hero * cell;
        self.hit_events.push(Hit {
            at: at.unwrap_or(people.npcs[j].character.position + Vec3::Y),
            round: self.firing,
            kind: key.unwrap_or(0),
            struck: Struck::Person(j),
            cell: Some(cell),
        });
        people.npcs[j].last_hit = at.map(|p| (p, push));
        if self.crew_firing {
            let killed = people.npcs[j].shot_by_army(taken, push, 0);
            people.war_tally.1 += 1;
            people.war_tally.2 += u32::from(killed);
            return false;
        }
        let n = &mut people.npcs[j];
        let counts = n.alive && n.soldier;
        n.how = crate::npc::How::Shot;
        let killed = n.hurt(taken, push) && n.soldier;
        self.hits += 1;
        if counts {
            self.tally.hits += 1;
            self.tally.dealt += taken;
            self.tally.kills += u32::from(killed);
        }
        killed
    }

    /// What a soldier's round does to her: his template's gun's round's
    /// `Damage` times the game's damage table's `Hero` row for its
    /// `DamageKey` (a round without a key is a `Bullet`); the Assault
    /// Rifle Bullet's [`NPC_DAMAGE`] when his template names no gun, or
    /// the table isn't found.
    /// Soldier `i`'s blow (the close-quarters cycle's strike,
    /// [`m2_engine::ai_close`]): the melee message the player's button
    /// posts, handled at 0x8222B2E8 (research thread, 360 notes s21). It
    /// lands on her within the `Bash` record's `BashRange` (1 m)
    /// beyond the two bodies, and she takes the damage table's cell for
    /// her row (`Hero`) and `MeleeBash` (0x29EFE0B5, as damage of type
    /// 3). Not yet: the 60 / 300 shove and the 6 s knockdown it gives a
    /// human, and her 0.15 camera shake.
    fn npc_melee(&mut self, f: &mut Field<'_>, i: usize) {
        let n = &f.people.npcs[i];
        // His gun's sound set, which his blow is heard by ([`Blow`]).
        let set = n.gun.as_ref().and_then(|g| self.gun_sound_set(g.template));
        // Going for another army, he strikes the enemy his blow reaches,
        // by their own row for a `MeleeBash`, not to her account (the same
        // boxes as hers, inferred).
        if n.foe_at.is_some() {
            let (from, facing, by) = (n.character.position, n.facing, n.shooter);
            let melee = Some(m2_assets::name_hash("MeleeBash"));
            let struck = (0..f.people.npcs.len()).find(|&j| {
                let o = &f.people.npcs[j];
                let p = &o.character;
                j != i
                    && o.alive
                    && f.people.enemies(i, j)
                    && [&m2_engine::melee::HIGH, &m2_engine::melee::LOW]
                        .iter()
                        .any(|b| {
                            m2_engine::melee::reaches(
                                b, from, facing, p.position, p.radius, p.height,
                            )
                        })
            });
            if let Some(j) = struck {
                let taken = self.on_person(&f.people.npcs[j], melee);
                let killed = f.people.npcs[j].shot_by_army(taken, Vec3::ZERO, by);
                self.blows.push(Blow {
                    at: from + Vec3::Y,
                    set,
                    struck: Struck::Person(j),
                });
                f.people.war_tally.1 += 1;
                f.people.war_tally.2 += u32::from(killed);
            }
            return;
        }
        if f.player.driving.is_some() || !n.alive {
            return;
        }
        // As her bash: he hits her if she is in either box ahead of him
        // (the high one standing, the low one lying or crouched).
        let from = n.character.position;
        let her = &f.player.character;
        let meets = |b: &m2_engine::melee::BashBox| {
            m2_engine::melee::reaches(b, from, n.facing, her.position, her.radius, her.height)
        };
        if !meets(&m2_engine::melee::HIGH) && !meets(&m2_engine::melee::LOW) {
            return;
        }
        self.blows.push(Blow {
            at: from + Vec3::Y,
            set,
            struck: Struck::Her,
        });
        let melee = m2_assets::name_hash("MeleeBash");
        let damage = self
            .damage_table
            .as_ref()
            .and_then(|t| t.scale(m2_assets::name_hash("Hero"), melee))
            .unwrap_or(0.0);
        let lost = self.hurt_player(f, damage, Some(from));
        eprintln!(
            "melee: a soldier's blow lands on her: {damage:.1} ({lost:.1} lost), shake {}",
            m2_engine::melee::SHAKE_HIT
        );
        // Bashed and alive, she staggers (the 360's picker: a player's
        // character by a melee bash).
        let direction = (f.player.character.position - from).with_y(0.0);
        f.player.stagger(
            &m2_engine::stagger::Event {
                direction,
                direct: true,
                melee: true,
                key: None,
            },
            self.untouchable(),
        );
    }

    fn npc_round(&self, gun: Option<m2_engine::tuning::HandGun>) -> f32 {
        let Some(g) = gun else { return NPC_DAMAGE };
        let key = g
            .damage_key
            .filter(|&k| k != 0)
            .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        self.damage_table
            .as_ref()
            .and_then(|t| t.scale(m2_assets::name_hash("Hero"), key))
            .map_or(NPC_DAMAGE, |scale| g.damage * scale)
    }

    /// What she takes of a round of `DamageKey` `key`: the table's `Hero`
    /// row (a round without a key is a `Bullet`), all of it without one.
    fn hero_scale(&self, key: Option<u32>) -> f32 {
        let key = key
            .filter(|&k| k != 0)
            .unwrap_or_else(|| m2_assets::name_hash("Bullet"));
        self.damage_table
            .as_ref()
            .and_then(|t| t.scale(m2_assets::name_hash("Hero"), key))
            .unwrap_or(1.0)
    }

    /// Explosion template `blast` going off at `at`, by its own `Radius`,
    /// `Damage` and `MinDamage` and the damage table's scale for its
    /// `DamageKey` (people's `Human` row, the hero's `Hero` row, vehicles' own row;
    /// their `ExplosionFudge` scales only how far it throws them). Without one, the old blast
    /// ([`Combat::explode`]).
    fn explode_blast(&mut self, f: &mut Field<'_>, at: Vec3, blast: Option<Blast>) {
        self.explode_keyed(f, at, blast, None);
    }

    /// What the damage table's `Hero` row takes of a blast of kind `key`
    /// (0x82291640 -> 0x823987D0: a key the table lacks finds its first
    /// column); without a table or a key, the cells as read
    /// ([`HeroDamage`]).
    fn on_her(&self, key: Option<u32>) -> f32 {
        let named = |name| key == Some(m2_assets::name_hash(name));
        match (self.damage_table.as_ref(), key) {
            (Some(t), Some(k)) => t.cell(m2_assets::name_hash("Hero"), k),
            _ if named("ExplosionLarge") => self.hero_damage.explosion_large,
            _ if named("BulletLarge") => self.hero_damage.bullet_large,
            _ => self.hero_damage.explosion,
        }
    }

    /// Where a blast `b` at `at` can find her, a metre over her feet
    /// (0x82291B88's box search of the physics world): on foot, or seated
    /// in a `bIsRiderVulnerable` seat, whose rider's body stays in the
    /// world ([`Player::seat_exposed`]). And which of the blasts it joins
    /// ([`Blast::apart`]) reach her there, each with its share and way
    /// ([`blast_reach`]): each is searched for with its own reach and
    /// casts its own rays.
    fn blasts_on_her(
        &self,
        f: &Field<'_>,
        at: Vec3,
        b: &Blast,
        cone: Option<(f32, f32)>,
    ) -> (Option<Vec3>, Vec<(BlastPart, f32, Vec3)>) {
        use m2_engine::blast_cover;
        let c = &f.player.character;
        let her_at = match f.player.driving {
            None => Some(c.position + Vec3::Y),
            Some(_) => f.player.seat_exposed,
        };
        let Some(p) = her_at
            .filter(|&p| cone.is_none_or(|(arc, facing)| blast_cover::in_arc(arc, facing, at, p)))
        else {
            return (her_at, Vec::new());
        };
        let feet = p - Vec3::Y;
        let lo = feet - Vec3::new(c.radius, 0.0, c.radius);
        let hi = feet + Vec3::new(c.radius, c.height, c.radius);
        let hits = (b.apart().into_iter())
            .filter_map(|part| {
                let reach = part.radius.max(0.5);
                if !blast_cover::found(at, reach, lo, hi) {
                    return None;
                }
                let boxed = |p: Vec3| (p - at).abs().max_element() <= reach;
                let others = (f.people.npcs.iter())
                    .filter(|n| boxed(n.character.position))
                    .count();
                let mode = blast_cover::mode(part.detail, others + usize::from(boxed(c.position)));
                let (share, way) = blast_reach(f.physics, mode, at, feet, f.player.facing)?;
                Some((part, share, way))
            })
            .collect();
        (her_at, hits)
    }

    /// [`explode_blast`](Self::explode_blast) of a round whose own
    /// `DamageKey` is `key` (a rocket's `Rocket`): a vehicle part with a
    /// key of its own at the blast's heart (a tank's weak point) has the
    /// vehicle take [`DamageTable::weak_point`] times its share.
    fn explode_keyed(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        blast: Option<Blast>,
        key: Option<u32>,
    ) {
        let Some(b) = blast else {
            // No `Explosive` behind it: the 360 makes no area damage and
            // no push (0x82291440 is made only for one), so nothing is
            // hurt or thrown; its burst and flash show.
            self.burst(at, 1.0, None);
            self.show_fx(fx::GRENADE, at);
            return;
        };
        // The physics world's explosion action (0x82154F60) pushes plants
        // too.
        self.foliage_blasts.push((at, b.radius, b.max_force));
        // A blast with an arc reaches only what lies within it
        // ([`m2_engine::blast_cover::in_arc`], 0x82291B88): a muzzle
        // blast, whose flash the shot already shows.
        let cone = self.blast_cone.take();
        if cone.is_none() {
            // Fire and smoke the size of a grenade's at its 5 m reach.
            self.burst(
                at,
                (b.radius / 5.0).clamp(0.4, 3.0),
                Some(Blasted::Id(b.template)),
            );
            self.game_fx.push(GameFx {
                template: FxTemplate::Id(b.template),
                at,
                hold: None,
                turn: None,
                owner: None,
                surface: None,
            });
        }
        let reach = b.radius.max(0.5);
        let in_cone = |p: Vec3| {
            cone.is_none_or(|(arc, facing)| m2_engine::blast_cover::in_arc(arc, facing, at, p))
        };
        // What stands between: the rays its `Detail` casts at each person
        // before hurting them, the damage times the clear rays' share
        // ([`m2_engine::blast_cover`], 0x82291B88 and 0x82292778). The
        // 360 counts a target found when its box search (±reach) meets it,
        // and hurts the step after; here the people in that box, at once.
        let boxed = |p: Vec3| (p - at).abs().max_element() <= reach;
        let targets = f
            .people
            .npcs
            .iter()
            .filter(|n| boxed(n.character.position))
            .count()
            + usize::from(boxed(f.player.character.position));
        let mode = m2_engine::blast_cover::mode(b.detail, targets);
        // What of it gets to her, taken before it moves anyone.
        let (her_at, her_hits) = self.blasts_on_her(f, at, &b, cone);
        let physics: &Physics = f.physics;
        let through = |feet: Vec3, facing: f32, gun: Option<u32>| {
            let clear: Vec<bool> = m2_engine::blast_cover::rays(mode, at, feet, facing)
                .into_iter()
                .map(|(from, to)| way_clear(physics, from, to, gun))
                .collect();
            m2_engine::blast_cover::share(mode, &clear)
        };
        // Found by its box search: a person whose body (their capsule's
        // box) meets the box ±reach about it, past the reach too in its
        // corners, where the falloff leaves the template's least
        // ([`m2_engine::blast_cover::found_damage`], 0x82291640).
        let body =
            |feet: Vec3, r: f32, h: f32| (feet - Vec3::new(r, 0.0, r), feet + Vec3::new(r, h, r));
        let hit_by =
            |d: f32| m2_engine::blast_cover::found_damage(b.damage, b.min_damage, reach, d);
        f.people.watch_blast(f.physics, at, reach);
        let mut killed = false;
        for j in 0..f.people.npcs.len() {
            // Their own row of the damage table for its `DamageKey`; all
            // of it without a key.
            let scale = match b.key {
                Some(_) => self.on_person(&f.people.npcs[j], b.key),
                None => 1.0,
            };
            let (is_found, cover) = {
                let n = &f.people.npcs[j];
                let c = &n.character;
                let (lo, hi) = body(c.position, c.radius, c.height);
                let is_found =
                    m2_engine::blast_cover::found(at, reach, lo, hi) && in_cone(c.position);
                (
                    is_found,
                    if is_found {
                        through(c.position, n.feet(), n.at_gun)
                    } else {
                        1.0
                    },
                )
            };
            let n = &mut f.people.npcs[j];
            let d = n.chest().distance(at);
            if is_found {
                // No push of its own (0x8215C560 pushes only a ragdoll
                // that runs): the launch throws them once limp.
                killed |=
                    n.hurt_by_blast(hit_by(d) * scale * cover, Vec3::ZERO, b.key, at) && n.soldier;
                if d < reach {
                    self.launch_person(&mut f.people.npcs, j, at, (b.radius, b.max_force));
                }
                f.people.npcs[j].panic(at);
            } else if d < reach * 3.0 {
                n.panic(at);
            }
        }
        self.blast_gunners(
            f.physics,
            (at, reach),
            hit_by,
            |feet, _| in_cone(feet),
            (b.key, Some(mode)),
        );
        self.blast_explosives(
            (f.explosives, f.physics),
            at,
            reach,
            |d| b.damage_at(d),
            (b.key, Some(mode)),
        );
        let d = her_at
            .unwrap_or(f.player.character.position + Vec3::Y)
            .distance(at);
        if d < reach * 2.0 && (her_hits.is_empty() || self.spare_her) {
            eprintln!(
                "blast: {:08x} {d:.1} m off spares her: {}",
                b.template,
                if self.spare_her {
                    "the wreck she rode spares her"
                } else if her_at.is_none() {
                    "she is in a closed seat"
                } else {
                    "past its reach, or behind cover"
                }
            );
        }
        // Whoever is in its reach, on the ground or not: the 360's area
        // damage has no grounded test (0x82291B88's target filter is the
        // body's type, an angle and a player's group). A seated rider is
        // among its targets only in an exposed seat (above).
        if !self.spare_her {
            for (part, share, way) in &her_hits {
                let before = self.hp;
                if *share < 1.0 {
                    eprintln!(
                        "blast: {:08x}: {share:.1} of it gets past what is between",
                        part.template
                    );
                }
                let d = way.length();
                let hit = m2_engine::blast_cover::found_damage(
                    part.damage,
                    part.min_damage,
                    part.radius.max(0.5),
                    d,
                );
                // Her cell: the damage table's `Hero` row for the blast's
                // own key, a key the table lacks finding its first column
                // (0x82291640 -> 0x823987D0); without a table, the cells
                // as read.
                let hers = self.on_her(part.key);
                let lost = self.hurt_player(f, hit * hers * share, Some(at));
                eprintln!("hurt: her health {before:.1} -> {:.1}", self.hp);
                eprintln!(
                    "blast: {:08x} reaches her {d:.1} m off: {hit:.1} x {hers} = {lost:.1} lost",
                    part.template
                );
                self.tally.taken_blasts += lost;
            }
            // After all of it, so that one it kills does not stagger.
            for (part, _, way) in her_hits {
                self.blast_staggers_her(f, way, part.key);
            }
        }
        for (i, v) in f.vehicles.iter_mut().enumerate() {
            let Some(id) = v.id else { continue };
            let Some(body) = f.physics.vehicle_transform(id) else {
                continue;
            };
            let (lo, hi) = v.spec.bounds;
            let centre = body.transform_point3((lo + hi) * 0.5);
            let d = box_distance(body, (lo, hi), at);
            if !in_cone(centre) {
                continue;
            }
            if d < reach && !v.wrecked {
                // What stands between it and the blast: rays at its box
                // (0x82291B88), clear when they meet nothing or it.
                let (lo, hi) = world_box(body, v.spec.bounds);
                let clear: Vec<bool> = m2_engine::blast_cover::box_rays(mode, at, lo, hi)
                    .into_iter()
                    .map(|(from, to)| {
                        let way = to - from;
                        let len = way.length();
                        len < 1e-3
                            || match f.physics.cast_ray_vehicle(from, way / len, len, None) {
                                None => true,
                                Some((_, hit)) => hit == Some(id),
                            }
                    })
                    .collect();
                let cover = m2_engine::blast_cover::share(mode, &clear);
                let weak = self.weak_point(v, body, at, key);
                if weak != 1.0 {
                    eprintln!("weak point: {} takes {weak:.1}x of the blast", v.spec.label);
                }
                if cover < 1.0 {
                    eprintln!(
                        "blast: {:.1} of it gets past what is between to {}",
                        cover, v.spec.label
                    );
                }
                let weak = weak * cover;
                let damage =
                    b.damage_at(d) * blast_cell(self.damage_table.as_ref(), v, b.key) * weak;
                let cell = blast_cell(self.damage_table.as_ref(), v, b.key) * weak;
                v.blast_parts(body, at, reach, |p| b.damage_at(p) * cell);
                self.hurt_vehicle(f.physics, v, i, damage);
            }
            // Every vehicle in its reach is pushed, whole or wrecked (the
            // wreck whose blast it is too), as the 360 pushes each moving
            // body it reaches (0x8215C560 -> 0x8215CBC8).
            if d < reach {
                let push = m2_engine::durability::BlastPush {
                    at,
                    radius: reach,
                    force: b.max_force,
                };
                blast_push_vehicle(f.physics, v, id, body, push);
            }
        }
        if killed {
            self.remarks.push(Remark::Kill(Vec::new()));
        }
        alarm_within(f.people, at, BLAST_AUDIBILITY);
    }

    /// The satellite-guided bomb landing at `at` ([`BOMB`]): a great
    /// fireball and a column of smoke, fires left burning about it;
    /// `push`, its blasts' push together ([`crate::destruct::together`]).
    pub fn bomb(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        push: Option<m2_engine::durability::BlastPush>,
    ) {
        self.blasts += 1;
        self.last_blast = Some(at);
        self.went_off.push(at);
        self.went_off_as.push(Some(Blasted::Named(fx::BOMB)));
        self.sounds.push(Sound::Bomb {
            at,
            of: Some(Blasted::Named(fx::BOMB)),
        });
        let hers = self.hero_damage;
        self.harm(
            f,
            at,
            BOMB,
            0.0,
            (false, None),
            (
                hers.explosion_large,
                m2_assets::name_hash("ExplosionLarge"),
                push,
            ),
        );
        self.show_fx(fx::BOMB, at);
        self.harm(
            f,
            at + Vec3::Y,
            BOMB_FRAG,
            0.0,
            (true, None),
            (hers.bullet_large, m2_assets::name_hash("BulletLarge"), None),
        );
        self.effect(
            Effect::Fire {
                at: at + Vec3::Y * 3.0,
                size: 16.0,
            },
            1.4,
        );
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::TAU / 8.0;
            let ring = Vec3::new(a.sin(), 0.3, a.cos());
            self.effect(
                Effect::Fire {
                    at: at + ring * 8.0,
                    size: 8.0,
                },
                1.0,
            );
            self.effect(
                Effect::Smoke {
                    at: at + ring * 7.0 + Vec3::Y * 2.0,
                    size: 8.0,
                },
                6.0,
            );
        }
        for k in 1..=5 {
            let k = k as f32;
            self.effect(
                Effect::Smoke {
                    at: at + Vec3::Y * (6.0 * k),
                    size: 10.0 + k,
                },
                7.0 + k,
            );
        }
        for k in 0..BOMB_FIRES {
            let a = k as f32 * std::f32::consts::TAU / BOMB_FIRES as f32 + self.random();
            let r = BOMB_FIRE_SPREAD * (0.7 + 0.6 * self.random());
            let (shortest, longest) = BOMB_FIRE_TIME;
            let burn = shortest + (longest - shortest) * (self.random() + 0.5);
            let spot = at + Vec3::new(a.sin() * r, 0.0, a.cos() * r);
            // On the ground: a bomb that hit a gate's top (which it brings
            // down) leaves its fires below.
            let ground = ground_under(f.physics, spot).unwrap_or(spot);
            self.fires.push((ground + Vec3::Y * 1.2, 2.5, burn, 0.0));
        }
        alarm_within(f.people, at, BLAST_AUDIBILITY);
    }

    /// An air strike's blast at `at`, as its explosion template has it:
    /// reaching `radius` metres with `damage` at its heart. Fire and smoke
    /// in proportion (the template's own effects aren't drawn yet).
    pub fn blast(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        radius: f32,
        damage: f32,
        least: f32,
        (template, kind, detail, push): (
            Option<u32>,
            Option<u32>,
            Option<u32>,
            Option<m2_engine::durability::BlastPush>,
        ),
    ) {
        let of = template.map(Blasted::Id);
        self.blasts += 1;
        self.last_blast = Some(at);
        if self.others_strike {
            self.others_went_off.push(at);
        }
        self.went_off.push(at);
        self.went_off_as.push(of);
        self.sounds.push(if radius >= BOMB.0 {
            Sound::Bomb { at, of }
        } else {
            Sound::Explosion { at, of }
        });
        // Its template's own `DamageKey`, as the 360's explosion record
        // takes it when made (0x82291440) and scales all it reaches by
        // (0x82291640); where none is read, an `Explosion` (inferred).
        let key = kind.unwrap_or_else(|| m2_assets::name_hash("Explosion"));
        let hers = self.on_her(Some(key));
        self.harm(
            f,
            at,
            (radius, damage),
            least,
            (false, detail),
            (hers, key, push),
        );
        self.show_fx(
            if radius >= BOMB.0 {
                fx::BOMB
            } else {
                fx::BOMBLET
            },
            at,
        );
        // Fire and smoke grow with the reach's square: a 20 m bomb's 10 m
        // across, a 15 m bomblet's under 6, so that forty bomblets
        // together don't fill the view. (Sizes judged by eye, not read.)
        let size = (radius * radius / 40.0).clamp(1.5, 12.0);
        self.effect(
            Effect::Fire {
                at: at + Vec3::Y * size * 0.2,
                size,
            },
            0.5 + size * 0.04,
        );
        let puffs = ((radius / 6.0) as usize).clamp(1, 6);
        for k in 0..puffs {
            let a = k as f32 * std::f32::consts::TAU / puffs as f32;
            let ring = Vec3::new(a.sin(), 0.4, a.cos()) * size * 0.4;
            self.effect(
                Effect::Smoke {
                    at: at + ring,
                    size: size * 0.6,
                },
                2.0 + size * 0.2,
            );
        }
        alarm_within(f.people, at, BLAST_AUDIBILITY);
    }

    /// Harm a blast's frag (template `template`) does around `at`,
    /// without fire of its own, heard only as its template says.
    pub fn harm_at(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        radius: f32,
        damage: f32,
        least: f32,
        (template, kind, detail): (u32, Option<u32>, Option<u32>),
    ) {
        self.sounds.push(Sound::Frag {
            at,
            of: Blasted::Id(template),
        });
        // Its own `DamageKey`, as [`blast`](Self::blast)'s; where none is
        // read, the satellite bomb's frag's (inferred).
        let key = kind.unwrap_or_else(|| m2_assets::name_hash("BulletLarge"));
        let hers = self.on_her(Some(key));
        self.harm(
            f,
            at,
            (radius, damage),
            least,
            (false, detail),
            (hers, key, None),
        );
    }

    /// The bomb's final strike at `at`, after it lands; `push`, its
    /// template's (`None` when it isn't read).
    pub fn final_strike(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        push: Option<m2_engine::durability::BlastPush>,
    ) {
        self.went_off.push(at);
        self.went_off_as.push(Some(Blasted::Named(fx::FINAL)));
        self.sounds.push(Sound::Explosion {
            at,
            of: Some(Blasted::Named(fx::FINAL)),
        });
        let hers = self.hero_damage.explosion_large;
        self.harm(
            f,
            at,
            BOMB_FINAL,
            0.0,
            (false, None),
            (hers, m2_assets::name_hash("ExplosionLarge"), push),
        );
        self.show_fx(fx::FINAL, at);
        self.effect(
            Effect::Fire {
                at: at + Vec3::Y,
                size: 6.0,
            },
            0.7,
        );
    }

    /// Harm from a blast at `at` out to `radius` metres: `damage` at its
    /// heart, falling off to nothing at the edge; with `cover`, what
    /// stands between (the ground, walls, props) stops it. People are
    /// thrown and those near run, vehicles hit hard enough are wrecked,
    /// every vehicle within `push`'s reach is pushed by it (the 360's
    /// blast push, [`blast_push_vehicle`]; `None` for a blast that pushes
    /// with another, or whose template isn't read), explosives within it
    /// go off. She takes `hers` of what
    /// reaches her ([`HeroDamage`]), each person what the damage table's
    /// row for their `ModifierKey` gives of damage kind `key`
    /// ([`on_person`](Self::on_person): a `HumanArmor` heavy half of an
    /// `Explosion`).
    fn harm(
        &mut self,
        f: &mut Field<'_>,
        at: Vec3,
        (radius, damage): (f32, f32),
        least: f32,
        (cover, detail): (bool, Option<u32>),
        (hers, key, push): (f32, u32, Option<m2_engine::durability::BlastPush>),
    ) {
        // The 360's falloff (0x82291640): `max(least, damage x (1 - d /
        // radius))` within the reach, `least` the template's `MinDamage`.
        let at_d = |d: f32| m2_engine::durability::blast_damage(damage, least, radius, d);
        // With its template's `Detail` (an explosion template's blast):
        // found by its box search, past the reach in its corners with
        // `least`, and hurt by the share of its rays that get through
        // ([`m2_engine::blast_cover`], 0x82291B88, 0x82292778, 0x82291640).
        let found_d = |d: f32| m2_engine::blast_cover::found_damage(damage, least, radius, d);
        let body =
            |feet: Vec3, r: f32, h: f32| (feet - Vec3::new(r, 0.0, r), feet + Vec3::new(r, h, r));
        let boxed = |p: Vec3| (p - at).abs().max_element() <= radius;
        let mode = detail.map(|dt| {
            let targets = f
                .people
                .npcs
                .iter()
                .filter(|n| boxed(n.character.position))
                .count()
                + usize::from(boxed(f.player.character.position));
            m2_engine::blast_cover::mode(dt, targets)
        });
        let key = Some(key);
        f.people.watch_blast(f.physics, at, radius);
        let physics: &Physics = f.physics;
        let shielded = |to: Vec3, gun: Option<u32>| {
            let way = to - at;
            let d = way.length();
            cover && d > 1.0 && !way_clear(physics, at, at + way * ((d - 0.5) / d), gun)
        };
        let through = |feet: Vec3, facing: f32, gun: Option<u32>| {
            let Some(mode) = mode else { return 1.0 };
            let clear: Vec<bool> = m2_engine::blast_cover::rays(mode, at, feet, facing)
                .into_iter()
                .map(|(from, to)| way_clear(physics, from, to, gun))
                .collect();
            m2_engine::blast_cover::share(mode, &clear)
        };
        let mut killed = false;
        for j in 0..f.people.npcs.len() {
            let chest = f.people.npcs[j].chest();
            let d = chest.distance(at);
            if d < radius * 2.0 {
                f.people.npcs[j].panic(at);
            }
            let hurt = if mode.is_some() {
                let n = &f.people.npcs[j];
                let c = &n.character;
                let (lo, hi) = body(c.position, c.radius, c.height);
                m2_engine::blast_cover::found(at, radius, lo, hi)
                    .then(|| found_d(d) * through(c.position, n.feet(), n.at_gun))
            } else {
                (d < radius && !shielded(chest, f.people.npcs[j].at_gun)).then(|| at_d(d))
            };
            let Some(hurt) = hurt else { continue };
            let own = self.on_person(&f.people.npcs[j], key);
            if d < radius {
                // By its template's `MaxForce` where read (0x8215C560
                // takes the explosion's own); the frag pushes with its
                // blast, and a blast with no template at all is not the
                // game's.
                let force = push.map_or(UNTEMPLATED_FORCE, |p| p.force);
                self.launch_person(&mut f.people.npcs, j, at, (radius, force));
            }
            let n = &mut f.people.npcs[j];
            killed |= n.hurt_by_blast(hurt * own, Vec3::ZERO, key, at) && n.soldier;
        }
        let by = |d| if mode.is_some() { found_d(d) } else { at_d(d) };
        // Without its `Detail`, what stands between shields them whole.
        self.blast_gunners(
            physics,
            (at, radius),
            by,
            |feet, gun| mode.is_some() || !shielded(feet + Vec3::Y, Some(gun)),
            (key, mode),
        );
        // A blast finds what its box search of the physics world meets
        // (0x82291B88: ±radius about it, 0x82153988): her body is there on
        // foot, and seated only in a `bIsRiderVulnerable` seat (getting in
        // takes it out of the world otherwise, 0x822A0958 and 0x821819E8).
        let on_foot = (f.player.driving.is_none() && f.player.landed)
            .then(|| f.player.character.position + Vec3::Y);
        let seated = f.player.driving.and(f.player.seat_exposed);
        // What she takes, and the way it comes.
        let her = on_foot.or(seated).and_then(|p| {
            if let Some(mode) = mode {
                let c = &f.player.character;
                let feet = p - Vec3::Y;
                let (lo, hi) = body(feet, c.radius, c.height);
                if !m2_engine::blast_cover::found(at, radius, lo, hi) {
                    return None;
                }
                let (share, way) = blast_reach(physics, mode, at, feet, f.player.facing)?;
                Some((found_d(way.length()) * share * hers, way))
            } else {
                let d = p.distance(at);
                (d < radius && !shielded(p, None)).then(|| (at_d(d) * hers, p - at))
            }
        });
        let mut wrecking = Vec::new();
        for (i, v) in f.vehicles.iter().enumerate() {
            let Some(body) = v.id.and_then(|id| physics.vehicle_transform(id)) else {
                continue;
            };
            let (lo, hi) = v.spec.bounds;
            let centre = body.transform_point3((lo + hi) * 0.5);
            let d = box_distance(body, (lo, hi), at);
            // With its `Detail`, rays at its box, clear on nothing or it.
            let share = match (mode, v.id) {
                (Some(mode), Some(id)) => {
                    let (lo, hi) = world_box(body, v.spec.bounds);
                    let clear: Vec<bool> = m2_engine::blast_cover::box_rays(mode, at, lo, hi)
                        .into_iter()
                        .map(|(from, to)| {
                            let way = to - from;
                            let len = way.length();
                            len < 1e-3
                                || match physics.cast_ray_vehicle(from, way / len, len, None) {
                                    None => true,
                                    Some((_, hit)) => hit == Some(id),
                                }
                        })
                        .collect();
                    m2_engine::blast_cover::share(mode, &clear)
                }
                _ => 1.0,
            };
            if d < radius && !shielded(centre, None) && share > 0.0 {
                wrecking.push((i, centre, 1.0 - d / radius, d, share));
            }
        }
        for (i, _, _, d, share) in wrecking {
            let v = &mut f.vehicles[i];
            let Some(id) = v.id else { continue };
            if v.wrecked {
                continue;
            }
            let cell = blast_cell(self.damage_table.as_ref(), v, key) * share;
            if let Some(body) = f.physics.vehicle_transform(id) {
                v.blast_parts(body, at, radius, |p| at_d(p) * cell);
            }
            self.hurt_vehicle(f.physics, v, i, at_d(d) * cell);
        }
        // Every vehicle in the push's reach, whole or wrecked by it, is
        // pushed as a templated blast pushes it ([`Self::blast_at`]'s
        // rule, 0x8215C560 -> 0x8215CBC8): no throw of its own for a wreck
        // beyond its death launch ([`Self::wreck`]).
        if let Some(push) = push {
            for v in f.vehicles.iter() {
                let Some(id) = v.id else { continue };
                let Some(body) = f.physics.vehicle_transform(id) else {
                    continue;
                };
                let (lo, hi) = v.spec.bounds;
                let d = box_distance(body, (lo, hi), push.at);
                if d < push.radius {
                    blast_push_vehicle(f.physics, v, id, body, push);
                }
            }
        }
        self.blast_explosives((f.explosives, f.physics), at, radius, at_d, (key, mode));
        if let Some((d, way)) = her {
            // For checking what hurts her (autoplay logs).
            eprintln!(
                "blast: at {at:.1}, she takes {d:.0}{}",
                if f.player.driving.is_some() {
                    " in her open seat"
                } else {
                    ""
                }
            );
            self.tally.taken_blasts += self.hurt_player(f, d, Some(at));
            self.blast_staggers_her(f, way, key);
        }
        if killed {
            self.remarks.push(Remark::Kill(Vec::new()));
        }
    }

    fn smoke_wrecks(&mut self, f: &mut Field<'_>, dt: f32) {
        // The effects vehicles' parts keep going (a burning hood, a
        // wreck's smoke and fire), as their state machines say.
        self.part_fx_next -= dt;
        let mut data_smoke = vec![false; f.vehicles.len()];
        let mut held = Vec::new();
        for (i, v) in f.vehicles.iter().enumerate() {
            let (Some(p), Some(dm)) = (&v.parts, v.spec.damage.as_deref()) else {
                continue;
            };
            let fx = p.emitters(dm);
            data_smoke[i] = !fx.is_empty();
            if self.part_fx_next > 0.0 || fx.is_empty() {
                continue;
            }
            let Some(body) = v.id.and_then(|id| f.physics.vehicle_transform(id)) else {
                continue;
            };
            for (k, (part, effect, at)) in fx.into_iter().enumerate() {
                // Its explosions went off as the state began
                // ([`Self::part_blasts`]).
                if self.wreck_blasts.contains_key(&effect) {
                    continue;
                }
                let key = (5 << 32) | ((i as u64) << 16) | ((part as u64) << 6) | (k as u64 & 63);
                held.push((effect, body.transform_point3(at), key, i, at));
            }
        }
        for (effect, at, key, i, local) in held {
            self.game_fx.push(GameFx {
                template: FxTemplate::Hash(effect),
                at,
                hold: Some(key),
                turn: None,
                // On the part's place on the body (the link table,
                // 0x83656008): it rides with the wreck.
                owner: Some((vehicle_owner(i), local, Quat::IDENTITY)),
                surface: None,
            });
        }
        if self.part_fx_next <= 0.0 {
            self.part_fx_next = PART_FX_EVERY;
        }
        let mut puffs = Vec::new();
        for (i, next) in &mut self.wrecks {
            *next -= dt;
            if *next > 0.0 {
                continue;
            }
            *next = 0.4;
            // Its parts' own smoke stands in for the made-up puffs.
            if data_smoke.get(*i).copied().unwrap_or(false) {
                continue;
            }
            let v = &f.vehicles[*i];
            if let Some(body) = v.id.and_then(|id| f.physics.vehicle_transform(id)) {
                let (lo, hi) = v.spec.bounds;
                let top = Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5);
                puffs.push((*i, body.transform_point3(top)));
            }
        }
        for (i, at) in puffs {
            self.effect(Effect::Smoke { at, size: 1.5 }, 3.0);
            for name in fx::WRECK {
                self.hold_fx(name, at, (3 << 32) | i as u64);
            }
        }
        let mut flames = Vec::new();
        self.fires.retain_mut(|(at, size, left, next)| {
            *left -= dt;
            *next -= dt;
            if *next <= 0.0 {
                *next = 0.3;
                flames.push((*at, *size));
            }
            *left > 0.0
        });
        for (at, size) in flames {
            let low = at.with_y(at.y - size.min(1.2) + 0.5);
            for name in fx::FIRE {
                self.hold_fx(name, low, place_key(5, at));
            }
            self.effect(
                Effect::Fire {
                    at: low,
                    size: (size * 0.5).clamp(0.8, 2.5),
                },
                0.5,
            );
            self.effect(
                Effect::Smoke {
                    at: low + Vec3::Y * 2.0,
                    size: (size * 0.6).clamp(1.0, 3.0),
                },
                3.0,
            );
        }
    }
}

/// The ground under `at` (from 6 m above it, so a spot up a slope is
/// found too, down to 60 m), seen through the state layers' models (a gate
/// a bomb brings down).
fn ground_under(physics: &Physics, at: Vec3) -> Option<Vec3> {
    let from = at + Vec3::Y * 6.0;
    physics
        .cast_ray_skipping(from, Vec3::NEG_Y, 60.0, |key| {
            matches!(key, StaticKey::Entity(_))
        })
        .map(|(d, _)| from - Vec3::Y * d)
}

/// The velocity at `speed` that lands a round of `GravityScale` `scale`
/// from `from` on `to`, as the 360's ordnance step flies it
/// ([`m2_engine::ordnance::step`]: its speed kept, its path bent by the
/// world's gravity times the scale): the lower arc, found by halving the
/// elevation's range; `None` where even 45 degrees up does not reach.
/// A round of no scale is aimed straight at it.
pub(crate) fn lob_round(from: Vec3, to: Vec3, speed: f32, scale: f32) -> Option<Vec3> {
    let d = to - from;
    let flat = d.with_y(0.0);
    let x = flat.length();
    if scale <= 0.0 || x < 1e-3 {
        return Some(d.normalize_or(Vec3::NEG_Y) * speed);
    }
    let way = flat / x;
    let aim = |up: f32| way * (speed * up.cos()) + Vec3::Y * (speed * up.sin());
    // Its height above `from` where it has come `x` across, flown at the
    // game's tick; `None` if it comes down past `d.y` short of that.
    let height_at = |up: f32| -> Option<f32> {
        const DT: f32 = 1.0 / 120.0;
        let (mut at, mut v) = (Vec3::ZERO, aim(up));
        for _ in 0..2400 {
            let (next, bent) =
                m2_engine::ordnance::step(at, v, scale, m2_engine::physics::WORLD_GRAVITY, DT);
            let (a, b) = (at.dot(way), next.dot(way));
            if b >= x {
                let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
                return Some(at.y + (next.y - at.y) * t);
            }
            if next.y < d.y - 50.0 || b < a {
                return None;
            }
            (at, v) = (next, bent);
        }
        None
    };
    let (mut lo, mut hi) = (-1.2f32, std::f32::consts::FRAC_PI_4);
    if height_at(hi).is_none_or(|h| h < d.y) {
        return None;
    }
    for _ in 0..30 {
        let mid = 0.5 * (lo + hi);
        if height_at(mid).is_some_and(|h| h >= d.y) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(aim(hi))
}

/// The next of [`Combat`]'s random numbers from `seed`, in [0, 1) (as
/// `Combat::random`, shifted up by a half).
fn unit_random(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

/// Both arcs at `speed` that lob a thrown thing from `from` down onto `to`
/// under `gravity`, the lower first, if it reaches.
fn lob_velocities(from: Vec3, to: Vec3, speed: f32, gravity: f32) -> Option<(Vec3, Vec3)> {
    let d = to - from;
    let flat = d.with_y(0.0);
    let x = flat.length();
    if x < 1e-3 {
        let v = d.normalize_or(Vec3::NEG_Y) * speed;
        return Some((v, v));
    }
    let v2 = speed * speed;
    let room = v2 * v2 - gravity * (gravity * x * x + 2.0 * d.y * v2);
    if room < 0.0 {
        return None;
    }
    let arc = |tan: f32| {
        let (sin, cos) = tan.atan().sin_cos();
        flat / x * (speed * cos) + Vec3::Y * (speed * sin)
    };
    Some((
        arc((v2 - room.sqrt()) / (gravity * x)),
        arc((v2 + room.sqrt()) / (gravity * x)),
    ))
}

/// A soldier's throw, as the 360's grenade gate solves it (0x822C6B78,
/// its arcs from 0x822CB3D0): from his eye, [`THROW_EYE`] over his feet,
/// at `15 + (d - 10) / 30 x 5` m/s for the target `d` metres off; aimed
/// [`THROW_SHORT`] short of the target along the line to it unless the
/// target is more than [`THROW_CLIMB`] above his eye, then moved by
/// `spread` (up to [`THROW_SPREAD`] across). The low arc, unless the
/// target is that far up and the high arc's flight is within
/// [`THROW_HIGH_TIME`]. Nothing checks the way is clear: the 360's solve
/// is the arc alone. Returns where it leaves his hand and its velocity.
fn soldier_lob(feet: Vec3, target: Vec3, spread: Vec3, gravity: f32) -> (Vec3, Vec3) {
    let eye = feet + Vec3::Y * THROW_EYE;
    let to = target - eye;
    let d = to.length();
    let speed = (d - 10.0) * (1.0 / 30.0) * 5.0 + 15.0;
    let climbs = to.y > THROW_CLIMB;
    let aim = if climbs {
        target
    } else {
        eye + to.normalize_or_zero() * (d - THROW_SHORT)
    } + spread;
    let velocity = match lob_velocities(eye, aim, speed, gravity) {
        Some((low, high)) => {
            let flat = (aim - eye).with_y(0.0).length();
            let time = flat / high.with_y(0.0).length().max(1e-3);
            if climbs && time <= THROW_HIGH_TIME {
                high
            } else {
                low
            }
        }
        None => farthest(aim - eye, speed),
    };
    (eye, velocity)
}

/// The log line of a soldier's throw from `from` at `at` with `velocity`
/// ([`soldier_lob`]): a game check's sign that the 360's solve ran.
fn throw_line(from: Vec3, at: Vec3, velocity: Vec3) -> String {
    format!(
        "grenade: a soldier throws from {from:.1} at {at:.1}, at {:.1} m/s as the 360 solves it",
        velocity.length()
    )
}

/// The soldier's throw's numbers (0x822C6B78): his eye over his feet
/// (0x820D2F68), how short of the target he aims (0x820C77A4), the climb
/// past which he aims at it and may throw high (0x820B7B6C), the spread
/// of the aim (0x820C77A4) and the high arc's longest flight, seconds
/// (0x820C7A20).
const THROW_EYE: f32 = 1.34;
const THROW_SHORT: f32 = 2.0;
const THROW_CLIMB: f32 = 4.0;
const THROW_SPREAD: f32 = 2.0;
const THROW_HIGH_TIME: f32 = 3.0;

/// Whether her knockdowns take a player's time down
/// ([`m2_engine::melee::PLAYER_KNOCKDOWN_SECONDS`], 0.5 s spread a fifth
/// either way) rather than the knockdown's own (5 s run over,
/// `TossGetupSeconds` tossed): 0x82423848 halves it for a person with a
/// player record (table 0x83657FA8; see
/// [`m2_engine::melee::knockdown_seconds`]). The one place her time down
/// is decided.
pub const HER_PLAYER_RECORD: bool = true;

/// Her knockdown: her time down (0x82423848, the human state record's
/// +0x38) and how her limp body has lain.
///
/// From the 360 code (0x8225CAE0, for a person in `KnockedDown` `Idle`):
/// `Stand` is posted once she has been down longer than her time down
/// and, her body being limp (kind 0xC), it has lain still over 0.5 s or
/// been limp over 19 s, kept as for the people by the limp body's update
/// 0x82190470 ([`crate::npc::LimpTimers`]: still is the body staying
/// within 0.1 m of where it settled). Her time down counts in
/// `KnockedDown` `Idle` only: 0x8225CAE0 compares it with the time spent
/// in that state, which `Upright` `KnockDown` leads to as it completes
/// (Xenia: `KnockedDown` from 0.33-0.36 s after the ragdoll goes limp;
/// the limp timers count from the limp itself). `KnockDown` completes
/// [`KNOCKDOWN_ENTER`] after the limp starts ([`Self::entering`]), not as
/// her rig's 1.0 s `KnockDown` clip ends. She
/// rises where the body lay, into her rig's `KnockedDown` `Getup` clip
/// (the on-foot tables' handle ade601a9, clip 0xAEB6C9BD; from samples),
/// as the people do.
/// Seconds from her ragdoll going limp to `KnockedDown` (her time down
/// counting from then). From the 360 code: `Upright` `KnockDown` has no
/// stance and action row of its own (the catch-all handle 74A3B540, which
/// no on-foot row gives), so it plays the on-foot table's stand-in clip
/// (`NO_ANIMATION` 0x9D886544, 82801508 / 82801650), and its `Complete`,
/// which the state table leads to `KnockedDown` `Idle`, comes as that
/// clip ends (82420A00). The stand-in runs 0.300 s (10 frames, read from
/// `vz.wad`). Xenia (getupa..c) sees `KnockedDown` 0x35365D24 0.33 to
/// 0.36 s after the limp starts: the clip's end plus the step it is
/// noticed on. The port waited for the 1.0 s `KnockDown` clip
/// (0xBE25DC0C) instead, some 0.7 s late.
pub const KNOCKDOWN_ENTER: f32 = 0.3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KnockedHer {
    pub seconds: f32,
    pub down_for: f32,
    pub body: crate::npc::LimpTimers,
    /// Seconds of `Upright` `KnockDown` left before she is in
    /// `KnockedDown` `Idle` and her time down starts to count.
    pub entering: f32,
    /// Getting up: seconds of the get-up clip left.
    pub rising: Option<f32>,
}

impl KnockedHer {
    /// A step of `dt` with her limp body's root at `at` (None: not
    /// known).
    pub fn step(&mut self, at: Option<Vec3>, dt: f32) {
        let falling = self.entering.min(dt).max(0.0);
        self.entering -= falling;
        self.down_for += dt - falling;
        self.body.step(at, dt);
    }

    /// Whether she gets up now (0x8225CAE0): in `KnockedDown` `Idle`,
    /// down longer than her time down, and her body at rest.
    pub fn stands(&self) -> bool {
        self.entering <= 0.0 && self.down_for > self.seconds && self.body.settled()
    }
}

/// The velocity at `speed` that lobs a round furthest along `way`: 45
/// degrees up.
fn farthest(way: Vec3, speed: f32) -> Vec3 {
    let flat = way.with_y(0.0).normalize_or(Vec3::Z);
    (flat + Vec3::Y).normalize() * speed
}

/// Gunfire or a blast at `at`: soldiers close by turn on the player,
/// those close by who don't fight run (not story characters).
fn alarm(people: &mut People, at: Vec3) {
    // Her gunfire as a gunshot stimulus, one for her (her weapons are
    // not told apart here).
    people
        .stimuli
        .shot(at, Some(crate::npc::HER), crate::npc::HER, None);
    for n in &mut people.npcs {
        if !n.alive {
            continue;
        }
        let d = n.character.position.distance(at);
        if n.soldier && !n.ai.flags.pacifist && d < ALERT_RANGE {
            n.alert = true;
        }
    }
    // A shot frightens civilians within 20 m of it, forced (the 360's
    // AIPed shot message, 0x82305438).
    people.fright(at, crate::npc::SHOT_CHATTER);
}

/// A blast's `Audibility`: the `Explosion` template's (from samples; most
/// of the explosions' templates have it).
const BLAST_AUDIBILITY: f32 = 100.0;

/// As [`alarm`], heard as far as `audibility` times a soldier's `Hearing`.
fn alarm_within(people: &mut People, at: Vec3, audibility: f32) {
    for n in &mut people.npcs {
        if !n.alive {
            continue;
        }
        let d = n.character.position.distance(at);
        if n.soldier && !n.ai.flags.pacifist && d < audibility * n.ai.hearing {
            n.alert = true;
        }
    }
    // An impact frightens civilians within 20 m of it, forced (0x823052A0).
    people.fright(at, crate::npc::IMPACT_CHATTER);
}

/// What a shot from `origin` along `dir` hits first within `far`: the
/// distance and the person hit, if a person (living, not `skip`).
fn cast_shot(
    physics: &Physics,
    people: &People,
    origin: Vec3,
    dir: Vec3,
    far: f32,
    skip: Option<usize>,
    own: Option<VehicleId>,
) -> Option<(f32, Option<usize>)> {
    let dir = dir.normalize_or_zero();
    let mut best: Option<(f32, Option<usize>)> = None;
    for (i, n) in people.npcs.iter().enumerate() {
        if Some(i) == skip || !n.alive || !n.landed {
            continue;
        }
        let body = shot_body(n);
        if let Some(t) = ray_capsule(origin, dir, body.a, body.b - body.a, body.radius)
            && t <= far
            && best.is_none_or(|b| t < b.0)
        {
            best = Some((t, Some(i)));
        }
    }
    let limit = best.map_or(far, |b| b.0);
    let world = match own {
        Some(v) => physics.cast_ray_past(origin, dir, limit, v),
        None => physics.cast_ray(origin, dir, limit),
    };
    if let Some((t, _)) = world {
        best = Some((t, None));
    }
    best
}

/// What of a blast at `at` that found her gets to her at `feet`, by the
/// rays of `mode`: the share of its damage and the way it comes, as long as
/// the distance it falls off over ([`m2_engine::blast_cover::reached`]);
/// `None` when all are stopped. One that casts none goes to a metre over
/// her feet (invented: the original's point for those was not read).
fn blast_reach(
    physics: &Physics,
    mode: m2_engine::blast_cover::Rays,
    at: Vec3,
    feet: Vec3,
    facing: f32,
) -> Option<(f32, Vec3)> {
    if mode == m2_engine::blast_cover::Rays::None {
        return Some((1.0, feet + Vec3::Y - at));
    }
    let rays = m2_engine::blast_cover::rays(mode, at, feet, facing);
    let clear: Vec<bool> = (rays.iter())
        .map(|&(from, to)| way_clear(physics, from, to, None))
        .collect();
    m2_engine::blast_cover::reached(&rays, &clear)
}

/// Whether nothing stands between `from` and `to`, bar emplaced gun `gun`:
/// a blast's rays at the one who sits at it (inferred: he stands up
/// against it).
fn way_clear(physics: &Physics, from: Vec3, to: Vec3, gun: Option<u32>) -> bool {
    let way = to - from;
    let len = way.length();
    len < 1e-3
        || match physics.cast_ray_keyed(from, way / len, len) {
            None => true,
            Some((.., hit)) => gun.is_some_and(|g| hit == Some(StaticKey::Entity(g))),
        }
}

/// Distance along the ray (unit `dir`) to where it passes within `radius`
/// of the segment from `a` to `a + seg`, or `None`.
fn ray_capsule(origin: Vec3, dir: Vec3, a: Vec3, seg: Vec3, radius: f32) -> Option<f32> {
    let w0 = origin - a;
    let (b, c, d, e) = (dir.dot(seg), seg.dot(seg), dir.dot(w0), seg.dot(w0));
    let den = c - b * b;
    let u = if den > 1e-6 {
        ((e - b * d) / den).clamp(0.0, 1.0)
    } else {
        (e / c).clamp(0.0, 1.0)
    };
    let on_seg = a + seg * u;
    let s = dir.dot(on_seg - origin).max(0.0);
    ((origin + dir * s).distance(on_seg) <= radius).then_some(s)
}

/// A held effect's key for a source that stays put (a fire, a marker):
/// its kind and where it is, to the decimetre.
fn place_key(kind: u64, at: Vec3) -> u64 {
    let q = |v: f32| u64::from((v * 10.0).round() as i32 as u16);
    (kind << 48) | (q(at.x) << 32) | (q(at.y) << 16) | q(at.z)
}

/// How far a lock held for `held` seconds has come on a weapon that
/// takes `time` to lock on, 0 to 1 (see [`Combat::homing`]).
fn lock_share(held: f32, time: f32) -> f32 {
    if time > 0.0 {
        (held / time).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// `--survival-check`: her health clamp and survival mode as the 360's
/// health change has them (0x822889F8), run on the game's own code with
/// one player: the clamp holds a hit at 3 and starts survival; a
/// crusher's hit goes past the clamp and does not; with the clamp off,
/// survival cuts a hit someone dealt to a tenth. Prints a line each and
/// PASS or FAIL; returns whether all passed.
pub fn survival_check() -> bool {
    let mut physics = Physics::new();
    let mut player = Player::new(0.0, 0.0, 0.0, None);
    let mut people = People::default();
    let arsenal = Arsenal::default();
    let mut vehicles = Vec::new();
    let mut explosives = [];
    let mut field = Field {
        physics: &mut physics,
        player: &mut player,
        people: &mut people,
        vehicles: &mut vehicles,
        arsenal: &arsenal,
        explosives: &mut explosives,
    };
    let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
    let mut all = true;
    let mut clamped = Combat {
        hp: 20.0,
        max_hp: 120.0,
        health_clamp: true,
        ..Combat::default()
    };
    clamped.hurt_player(&mut field, 50.0, Some(Vec3::ZERO));
    let ok = clamped.hp == 3.0 && clamped.survival;
    all &= ok;
    println!(
        "survival-check: clamp on, 20 hp, a 50 hit from someone: {} hp, survival {}: {}",
        clamped.hp,
        if clamped.survival { "on" } else { "off" },
        verdict(ok)
    );
    field.player.down = false;
    let mut crushed = Combat {
        hp: 20.0,
        max_hp: 120.0,
        health_clamp: true,
        ..Combat::default()
    };
    crushed.hurt_player_crushed(&mut field, 50.0, Vec3::ZERO);
    let ok = crushed.hp <= 0.0 && !crushed.survival;
    all &= ok;
    println!(
        "survival-check: clamp on, 20 hp, a 50 hit from a crusher: {} hp, survival {}: {}",
        crushed.hp,
        if crushed.survival { "on" } else { "off" },
        verdict(ok)
    );
    field.player.down = false;
    let mut cut = Combat {
        hp: 8.0,
        max_hp: 120.0,
        survival: true,
        ..Combat::default()
    };
    cut.hurt_player(&mut field, 30.0, Some(Vec3::ZERO));
    let ok = (cut.hp - 5.0).abs() < 1e-4;
    all &= ok;
    println!(
        "survival-check: survival on, clamp off, 8 hp, a 30 hit from someone: {} hp: {}",
        cut.hp,
        verdict(ok)
    );
    // The beat (0x82439B98): with the beat flag, the blur beats up to 2.5
    // within its 0.6 s; without it (the scripts' third argument false),
    // it stays at the game's 0.25.
    let peak = |beat: bool| {
        let mut c = Combat {
            survival: true,
            survival_beat: beat,
            ..Combat::default()
        };
        (0..12)
            .map(|_| c.survival_blur(0.05))
            .fold(0.0f32, f32::max)
    };
    let (with, without) = (peak(true), peak(false));
    let ok = (with - 2.5).abs() < 1e-3;
    all &= ok;
    println!(
        "survival-check: survival on with the beat: blur peaks at {with:.2} in 0.6 s: {}",
        verdict(ok)
    );
    let ok = (without - MOTION_BLUR).abs() < 1e-6;
    all &= ok;
    println!(
        "survival-check: survival on without the beat: blur stays at {without:.2}: {}",
        verdict(ok)
    );
    println!("survival-check: {}", verdict(all));
    all
}

#[cfg(test)]
pub(crate) mod tests {
    /// From the 360 code (0x8234E060): the reticle's spread is the gun's
    /// cone, made radians, times 1.8; the rifle's as its shots widen it.
    #[test]
    fn the_reticle_spread_is_the_cone_in_radians_times_1_8() {
        use super::{Combat, Weapon};
        let mut c = Combat::default();
        c.rifle.feel.scatter = [0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 0.5];
        let rest = c.reticle_spread().unwrap();
        assert!((rest - 2f32.to_radians() * 1.8).abs() < 1e-6, "{rest}");
        c.bloom.added = 1.0;
        let wide = c.reticle_spread().unwrap();
        assert!((wide - 3f32.to_radians() * 1.8).abs() < 1e-6, "{wide}");
        c.weapon = Weapon::Rpg;
        c.launcher.feel.scatter = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0];
        let rpg = c.reticle_spread().unwrap();
        assert!((rpg - 1f32.to_radians() * 1.8).abs() < 1e-6, "{rpg}");
    }

    /// PmcCon032 hands her the grenade launcher alone: it goes up in the
    /// launcher's place, a clip in, so it lobs its bursting rounds; a gun
    /// that fires rounds still takes the rifle's place.
    // 0x82296940: a rocket's own `Damage` goes to the object its line
    // struck, keyed by its `DamageKey`; one touching it but not struck
    // takes none (the port's old 0.5 m sphere reached both).
    #[test]
    fn a_rocket_s_own_damage_goes_to_the_object_it_struck() {
        use super::Combat;
        use m2_engine::physics::CollisionShape;
        let mut physics = m2_engine::Physics::new();
        let wall = CollisionShape::cuboid(Vec3::new(0.5, 2.0, 2.0));
        let (a, b) = (StaticKey::Entity(1), StaticKey::Entity(2));
        physics.add_static(a, &wall, Vec3::new(10.0, 2.0, 0.0), Quat::IDENTITY);
        physics.add_static(b, &wall, Vec3::new(10.0, 2.0, 4.2), Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        let mut c = Combat::default();
        let rocket = m2_assets::name_hash("Rocket");
        c.rocket_strikes_world(
            &physics,
            (Vec3::new(0.0, 2.0, 1.9), Vec3::X, 9.5),
            (100.0, false),
            Some(rocket),
        );
        assert_eq!(c.struck.len(), 1);
        assert_eq!(c.struck[0].key, Some(a));
        assert_eq!((c.struck[0].round, c.struck[0].kind), (100.0, rocket));
        // A line that strikes nothing keyed leaves nothing.
        c.rocket_strikes_world(
            &physics,
            (Vec3::new(0.0, 2.0, 30.0), Vec3::X, 9.5),
            (100.0, false),
            None,
        );
        assert_eq!(c.struck.len(), 1);
    }

    // The playtest bot tells its own rounds that strike short from those of
    // the soldiers about her by this.
    #[test]
    fn a_strike_on_the_world_says_whether_it_is_hers() {
        use m2_engine::physics::CollisionShape;
        let wall = CollisionShape::cuboid(Vec3::new(5.0, 5.0, 0.5));
        let mut physics = m2_engine::Physics::new();
        physics.add_static(StaticKey::Object(1), &wall, Vec3::Z * 10.5, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
        let mut field = Field {
            physics: &mut physics,
            player: &mut Player::new(60.0, 0.0, 0.0, None),
            people: &mut People::default(),
            vehicles: &mut Vec::new(),
            arsenal: &Arsenal::default(),
            explosives: &mut [],
        };
        let mut combat = Combat::default();
        let round = super::ArmyRound {
            from: Vec3::ZERO,
            spawn: None,
            shooter: 1,
            gun: None,
            at_her: false,
        };
        let line = (Vec3::ZERO, Vec3::Z);
        combat.army_round_lands(&mut field, round, line, Some((10.0, None)), None);
        for army in [true, false] {
            let hit = super::DirectHit {
                from: Vec3::ZERO,
                dir: Vec3::Z,
                d: 10.0,
                who: None,
                damage: 20.0,
                key: None,
                owner: None,
                army,
            };
            combat.round_strikes(&mut field, hit);
            combat.rocket_strikes(&mut field, hit);
        }
        let hers: Vec<_> = combat.struck.iter().map(|s| s.hers).collect();
        assert_eq!(hers, [false, false, false, true, true]);
    }

    // 0x8228B5F0: a person's bump hurts her only when the prop moves at
    // 1 m/s or more and closes at 6 m/s or more; then a hundredth of the
    // size times her cell (1 with no table), only past 1.
    #[test]
    fn a_prop_s_bump_hurts_her_only_when_it_comes_at_her() {
        use m2_engine::run_over::Event;
        let mut c = super::Combat::default();
        let hard = Event {
            size: 1000.0,
            closing: 8.0,
        };
        c.bumped_her(hard, 0.5, 0, Vec3::ZERO);
        c.bumped_her(
            Event {
                closing: 5.0,
                ..hard
            },
            8.0,
            0,
            Vec3::ZERO,
        );
        assert!(c.bumps_her.is_empty());
        c.bumped_her(hard, 8.0, 0, Vec3::X);
        assert_eq!(c.bumps_her, vec![(10.0, Vec3::X)]);
    }

    #[test]
    fn a_scripted_launcher_is_held_as_a_launcher() {
        use super::{Combat, Rifle, Rounds, Weapon};
        let mut c = Combat::default();
        let gl = Rifle::launcher(Weapon::GrenadeLauncher);
        let clip = gl.clip.max(1);
        c.scripted_gun(gl);
        assert_eq!(c.weapon, Weapon::GrenadeLauncher);
        assert_eq!(c.second, Some(Weapon::GrenadeLauncher));
        assert_eq!(c.launcher_rounds, Some(Rounds::of(clip, clip)));
        assert_eq!(c.rifle_rounds.total(), 0);
        let mut c = Combat::default();
        let rifle = c.carbine.clone();
        c.scripted_gun(rifle);
        assert_eq!(c.weapon, Weapon::Rifle);
        assert_eq!(c.second, None);
    }

    /// An AI crew's TOW wire runs from its gun node along the way the gun
    /// points (0x82295400 on the holder's aim node), turned with the
    /// vehicle; with no node, from the vehicle's place along its forward.
    #[test]
    fn a_crews_tow_wire_runs_along_its_gun() {
        use m2_math::glam::Quat;
        let mut v = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        let mut parked = crate::scene::ParkedVehicle {
            spec: {
                v.rest = vec![Mat4::from_translation(Vec3::new(0.5, 2.0, 1.0))];
                v.turret = vec![false];
                v.aimers.clear();
                v
            },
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
        // Facing +x, 10 m along z.
        let body = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(0.0, 0.0, 10.0),
        );
        let (from, dir) = super::gun_line(&parked, body, None);
        assert!(from.distance(Vec3::new(0.0, 0.0, 10.0)) < 1e-4, "{from}");
        assert!(dir.distance(Vec3::X) < 1e-4, "{dir}");
        let (from, dir) = super::gun_line(&parked, body, Some(0));
        assert!(from.distance(Vec3::new(1.0, 2.0, 9.5)) < 1e-4, "{from}");
        assert!(dir.distance(Vec3::X) < 1e-4, "{dir}");
        // A node turned 90 degrees on the hull: its own axis, not the hull's.
        parked.spec.rest[0] = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let (_, dir) = super::gun_line(&parked, body, Some(0));
        assert!(dir.distance(Vec3::NEG_Z) < 1e-4, "{dir}");
    }

    /// A collapse catches what is within 10 m of the building along one
    /// of its eight level ways, at the building's height: beside it, yes;
    /// 10.5 m off, or above its roof, no.
    #[test]
    fn a_collapse_catches_within_ten_metres_along_its_ways() {
        use super::{CollapseBox, collapse_catches_at};
        let (lo, hi) = (Vec3::ZERO, Vec3::new(10.0, 8.0, 10.0));
        let c = CollapseBox {
            world: (lo, hi),
            model: (Mat4::IDENTITY, lo, hi),
            shape: None,
        };
        // Standing on its ground, the program's default capsule.
        let cap = (0.4, 1.8);
        assert!(collapse_catches_at(&c, Vec3::new(-9.5, 0.0, 5.0), cap));
        assert!(collapse_catches_at(&c, Vec3::new(5.0, 0.0, 5.0), cap));
        // Off a corner, along a diagonal: 7 m each way is 9.9 m.
        assert!(collapse_catches_at(&c, Vec3::new(-7.0, 0.0, -7.0), cap));
        assert!(!collapse_catches_at(&c, Vec3::new(-10.5, 0.0, 5.0), cap));
        // On the roof's level above it: the level lines miss the box.
        assert!(!collapse_catches_at(&c, Vec3::new(5.0, 12.0, 5.0), cap));
        assert!(!collapse_catches_at(&c, Vec3::new(5.0, -0.5, 5.0), cap));
        // The lines start at the feet: a low wall coming down catches
        // those standing beside it (lines from the chest, 1.3 m up, passed
        // over it), but not one standing on something above its top.
        let wall = CollapseBox {
            world: (Vec3::ZERO, Vec3::new(10.0, 1.0, 10.0)),
            model: (Mat4::IDENTITY, Vec3::ZERO, Vec3::new(10.0, 1.0, 10.0)),
            shape: None,
        };
        assert!(collapse_catches_at(&wall, Vec3::new(-2.0, 0.0, 5.0), cap));
        assert!(!collapse_catches_at(&wall, Vec3::new(-2.0, 1.2, 5.0), cap));
    }

    /// The lines meet the building's shape, not its box (0x8216E330): a
    /// building that is one wall along the far side of its box catches
    /// those beside the wall, not those its box alone would reach.
    #[test]
    fn a_collapse_meets_the_buildings_shape_not_its_box() {
        use super::{CollapseBox, collapse_catches_at};
        let (lo, hi) = (Vec3::ZERO, Vec3::new(10.0, 8.0, 10.0));
        let wall = m2_engine::CollisionShape::mesh(
            &[
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(10.0, 8.0, 0.0),
                Vec3::new(10.0, 8.0, 10.0),
                Vec3::new(10.0, 0.0, 10.0),
            ],
            &[[0, 1, 2], [0, 2, 3]],
        );
        let mut c = CollapseBox {
            world: (lo, hi),
            model: (Mat4::IDENTITY, lo, hi),
            shape: None,
        };
        let cap = (0.4, 1.8);
        let near_side = Vec3::new(-9.5, 1.0, 5.0);
        let far_side = Vec3::new(14.0, 1.0, 5.0);
        assert!(collapse_catches_at(&c, near_side, cap));
        c.shape = wall;
        assert!(c.shape.is_some());
        assert!(!collapse_catches_at(&c, near_side, cap));
        assert!(collapse_catches_at(&c, far_side, cap));
    }

    /// Knocked down for 5 s, she stands once that is past and her body
    /// has lain still half a second; tumbling, not before 19 s limp.
    #[test]
    fn her_time_down_counts_from_knocked_down_not_the_fall() {
        use super::KnockedHer;
        // 0.35 s of `KnockDown` first, then 1 s down: lying still all
        // along, she stands after 1.35 s, not 1.
        let mut k = KnockedHer {
            seconds: 1.0,
            entering: 0.35,
            ..KnockedHer::default()
        };
        let mut t = 0.0f32;
        while !k.stands() && t < 5.0 {
            k.step(Some(Vec3::ZERO), 0.05);
            t += 0.05;
        }
        // 1.35 s, to the step (1.0 s of time down from 0.35 s in).
        assert!(t > 1.3 && t < 1.42, "{t} {k:?}");
        // The stand-in clip's 0.3 s (Xenia: 0.33 to 0.36 s, to the step),
        // well before her 1 s `KnockDown` clip would end.
        const { assert!(KNOCKDOWN_ENTER >= 0.3 && KNOCKDOWN_ENTER < 0.37) };
        // The still timer counts from the limp itself: 0.5 s still is met
        // before the time down, which decides.
        assert!(k.body.still > 1.25, "{k:?}");
    }

    #[test]
    fn she_gets_up_after_her_time_down_once_still() {
        use super::KnockedHer;
        let mut k = KnockedHer {
            seconds: 5.0,
            ..KnockedHer::default()
        };
        for _ in 0..50 {
            k.step(Some(Vec3::ZERO), 0.1);
        }
        assert!(!k.stands(), "{k:?}");
        k.step(Some(Vec3::ZERO), 0.11);
        assert!(k.stands());
        // Rolling 0.1 m a step: never still, up only past 19 s limp.
        let mut rolling = KnockedHer {
            seconds: 5.0,
            ..KnockedHer::default()
        };
        let mut x = 0.0;
        for _ in 0..189 {
            x += 0.1;
            rolling.step(Some(Vec3::X * x), 0.1);
        }
        assert!(!rolling.stands());
        rolling.step(Some(Vec3::X * (x + 0.1)), 0.2);
        assert!(rolling.stands());
        // A body lying put while a limb swings (0x82190470 reads only the
        // body's place): it drifts 5 cm about where it settled, and is
        // still.
        let mut twitching = KnockedHer {
            seconds: 1.0,
            ..KnockedHer::default()
        };
        for i in 0..20 {
            let wobble = if i % 2 == 0 { 0.05 } else { -0.04 };
            twitching.step(Some(Vec3::new(wobble, 0.0, 0.0)), 0.1);
        }
        assert!(twitching.stands(), "{twitching:?}");
    }

    /// A template's blast for the tests: 9 m, 100 at its heart falling
    /// to nothing at its edge, `Explosion`, a push of 300.
    pub(crate) fn test_blast() -> Blast {
        Blast {
            template: 1,
            radius: REACH,
            damage: 100.0,
            min_damage: 0.0,
            max_force: 300.0,
            key: Some(m2_assets::name_hash("Explosion")),
            detail: 0,
            arc: 0.0,
            parts: None,
        }
    }

    /// A knockdown's length is spread by the engine's own random draws
    /// from its start-up seed, not by how many blows have landed: from a
    /// fresh start the first two fell for about 6.66 and 6.21 seconds
    /// (worked by hand from 0x94153A94).
    #[test]
    fn knockdowns_are_spread_by_the_engine_s_draws() {
        use m2_engine::melee::{KNOCKDOWN_SECONDS, knockdown_seconds};
        let mut combat = Combat::default();
        let mut next = || knockdown_seconds(KNOCKDOWN_SECONDS, false, combat.knock_rng.unit());
        assert!((next() - 6.663_352).abs() < 1e-4);
        assert!((next() - 6.213_857).abs() < 1e-4);
        assert!((next() - 6.754_052).abs() < 1e-4);
    }

    /// An effect set off along a way is turned so its +Z lies along it
    /// and its +Y stays up: the launcher's flash (+Z) goes out of the
    /// barrel, the rocket's smoke (-Z) out of its tail, not up.
    #[test]
    fn effects_set_off_along_a_way_turn_their_z_to_it() {
        let ahead = Vec3::new(1.0, 0.2, -1.0).normalize();
        let t = fx_turn(ahead * 25.0).expect("a way");
        assert!((t * Vec3::Z).distance(ahead) < 1e-5);
        assert!((t * Vec3::NEG_Z).distance(-ahead) < 1e-5);
        assert!((t * Vec3::Y).y > 0.9);
        assert!((t * Vec3::X).y.abs() < 1e-5);
        // Straight up: still a frame; no way, none.
        let up = fx_turn(Vec3::Y).expect("up");
        assert!((up * Vec3::Z).distance(Vec3::Y) < 1e-5);
        assert!(fx_turn(Vec3::ZERO).is_none());
    }

    /// The Stinger's 2 s lock: half way after a second, whole at 2 and
    /// after; a weapon with no time to wait is locked at once.
    #[test]
    fn a_lock_comes_on_over_the_weapons_lock_on_time() {
        assert_eq!(super::lock_share(0.0, 2.0), 0.0);
        assert_eq!(super::lock_share(1.0, 2.0), 0.5);
        assert_eq!(super::lock_share(2.0, 2.0), 1.0);
        assert_eq!(super::lock_share(5.0, 2.0), 1.0);
        assert_eq!(super::lock_share(0.0, 0.0), 1.0);
    }

    use super::*;

    // A vehicle's world box, for the blast's rigid push: turned a
    // quarter, its length lies along x.
    #[test]
    fn a_vehicles_world_box_is_its_box_as_placed() {
        let at = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(10.0, 1.0, 0.0),
        );
        let (lo, hi) = world_box(at, (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0)));
        assert!((lo - Vec3::new(8.0, 1.0, -1.0)).length() < 1e-4);
        assert!((hi - Vec3::new(12.0, 2.5, 1.0)).length() < 1e-4);
    }

    /// A tank gun's muzzle blast (its flash's `Explosive`, 180 degrees)
    /// hurts her ahead of the muzzle, not behind it (0x82291B88's arc).
    #[test]
    fn a_muzzle_blast_hurts_only_ahead_of_the_gun() {
        let lost = |ahead: bool| {
            let mut physics = crate::npc::tests::ground();
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            for _ in 0..usize::from(crate::player::SETTLED) {
                player.update(&physics, crate::player::Intent::default(), 1.0 / 60.0);
            }
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            let mut combat = Combat {
                hp: 120.0,
                max_hp: 120.0,
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let her = field.player.character.position;
            let muzzle = her + Vec3::new(0.0, 1.0, if ahead { -3.0 } else { 3.0 });
            let b = Blast {
                template: 0x8000_8021,
                radius: 8.0,
                damage: 150.0,
                min_damage: 0.0,
                max_force: 0.0,
                key: None,
                detail: 2,
                arc: 180.0,
                parts: None,
            };
            // The gun points +z: she is ahead of it at -3, behind at +3.
            combat
                .muzzle_blasts
                .push((b, muzzle, m2_engine::blast_cover::heading(Vec3::Z)));
            combat.step(&mut field, Trigger::default(), 1.0 / 60.0);
            120.0 - combat.hp
        };
        assert!(lost(true) > 0.0);
        assert_eq!(lost(false), 0.0);
    }

    /// One blast that wears two civilians down, killing neither, has both
    /// lying (`KnockedDown.Idle`) in the same update: the scripts hear of
    /// the two at once.
    #[test]
    fn one_blast_knocks_two_down_in_the_same_update() {
        let mut physics = crate::npc::tests::ground();
        let mut player = Player::new(40.0, 0.0, 0.0, None);
        let mut people = People::default();
        for (x, entity) in [(-0.8, 1), (0.8, 2)] {
            let mut n = crate::npc::Npc::new(
                0,
                &crate::npc::tests::rig(),
                Vec3::new(x, 0.0, 0.0),
                0.0,
                crate::npc::Brain::Post { facing: 0.0 },
                Some(entity),
            );
            n.soldier = false;
            n.unkillable = true;
            people.npcs.push(n);
        }
        let mut vehicles: Vec<ParkedVehicle> = Vec::new();
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &Arsenal::default(),
            explosives: &mut [],
        };
        // As `Explosion (Cluster Bomb)`'s reach and damage (from samples).
        let b = Blast {
            template: 1,
            radius: 5.0,
            damage: 300.0,
            min_damage: 50.0,
            max_force: 0.0,
            key: None,
            detail: 2,
            arc: 0.0,
            parts: None,
        };
        combat.explode_keyed(&mut field, Vec3::new(0.0, 0.1, 0.0), Some(b), None);
        let mut lying = [None; 2];
        for tick in 0..60 {
            field
                .people
                .casualties_down(&mut m2_game::script_math::EngineRng::default());
            for (n, at) in field.people.npcs.iter_mut().zip(&mut lying) {
                assert!(n.alive);
                n.update_down(1.0 / 60.0);
                if at.is_none() && n.human_state() == "KnockedDown.Idle" {
                    *at = Some(tick);
                }
            }
        }
        assert!(lying[0].is_some() && lying[0] == lying[1], "{lying:?}");
    }

    /// The playtest's case with what is known: a story character the
    /// scripts keep from dying, under a satellite bomb. The log has them
    /// before the blast, what it did and where they ended up
    /// ([`crate::held_watch`]). This pins the logging only, not what the
    /// blast does to them, which is not settled.
    #[test]
    fn a_bomb_by_a_story_character_is_written_down() {
        let mut physics = crate::npc::tests::ground();
        let mut player = Player::new(60.0, 0.0, 0.0, None);
        let mut people = People::default();
        let mut n = crate::npc::Npc::new(
            0,
            &crate::npc::tests::rig(),
            Vec3::new(3.0, 0.0, 0.0),
            0.0,
            crate::npc::Brain::Post { facing: 0.0 },
            Some(0x42),
        );
        n.held = true;
        n.soldier = false;
        people.npcs.push(n);
        people.set_unkillable(0x42, true);
        people.watch.note_invincible(0x42, true);
        let mut vehicles: Vec<ParkedVehicle> = Vec::new();
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &Arsenal::default(),
            explosives: &mut [],
        };
        combat.bomb(&mut field, Vec3::ZERO, None);
        let mut rng = m2_game::script_math::EngineRng::default();
        for _ in 0..(22 * 60) {
            people.casualties_down(&mut rng);
            people.update(&mut physics, &[], Vec3::ZERO, None, 1.0 / 60.0);
            physics.step(1.0 / 60.0);
        }
        let lines = &people.watch.lines;
        for line in lines {
            println!("{line}");
        }
        let count = |of: &str| lines.iter().filter(|l| l.contains(of)).count();
        // The bomb and its frag each find them.
        assert_eq!(count("before it 0x00000042"), 2, "{lines:#?}");
        assert!(count("scripts' invincible true") > 0);
        assert!(count("unkillable true") > 0);
        for after in ["0.0 s after", "0.5 s after", "4.0 s after", "20.0 s after"] {
            let n = lines.iter().filter(|l| l.starts_with(after)).count();
            assert_eq!(n, 1, "{after}: {lines:#?}");
        }
        assert!(people.watch.followed.is_empty(), "followed for good");
    }

    /// #1760: a person of the scripts' in a cage 1.9 m high, a satellite
    /// bomb beside it. The blast knocks him down and throws him about in
    /// the cage, and he gets up in it; the roof holds. When she has been
    /// away and he wakes, he is in the cage still, not on top of it.
    #[test]
    fn a_caged_prisoner_stays_in_the_cage_after_a_bomb_beside_it() {
        const HIGH: f32 = 1.9;
        const DT: f32 = 1.0 / 60.0;
        // Feet, hips, spine, chest, head, then the legs and arms.
        let bones: [(u32, Option<u16>, [f32; 3]); 12] = [
            (1, None, [0.0, 0.0, 0.0]),
            (m2_assets::ragdoll::HIPS, Some(0), [0.0, 1.0, 0.0]),
            (m2_assets::ragdoll::CHEST, Some(1), [0.0, 0.2, 0.0]),
            (4, Some(2), [0.0, 0.35, 0.0]),
            (5, Some(1), [0.1, -0.05, 0.0]),
            (6, Some(4), [0.02, -0.45, 0.0]),
            (7, Some(1), [-0.1, -0.05, 0.0]),
            (8, Some(6), [-0.02, -0.45, 0.0]),
            (9, Some(2), [0.2, 0.25, 0.0]),
            (10, Some(8), [0.05, -0.28, 0.0]),
            (11, Some(2), [-0.2, 0.25, 0.0]),
            (12, Some(10), [-0.05, -0.28, 0.0]),
        ];
        let nodes = bones.map(|(name_hash, parent, at)| {
            let mut n = m2_assets::model::Node {
                name_hash,
                parent,
                ..Default::default()
            };
            n.local.m = Mat4::from_translation(at.into()).to_cols_array_2d();
            n.inverse_bind.m = Mat4::IDENTITY.to_cols_array_2d();
            n
        });
        let skeleton = std::sync::Arc::new(m2_engine::Skeleton::from_nodes(&nodes));
        for bomb in [
            Vec3::new(1.7, 0.0, 1.1),
            Vec3::new(-3.8, 0.0, 1.3),
            Vec3::new(2.3, 0.0, -6.6),
        ] {
            let mut physics = crate::npc::tests::ground();
            let mut people = People::default();
            let mut kind = crate::npc::tests::kind("Carmona", true);
            kind.rig.skeleton = skeleton.clone();
            people.add_kind(kind);
            let spawns = [m2_engine::world::SpawnPoint {
                template: Some("Carmona".into()),
                model: Some(0xbf83),
                ..crate::npc::tests::spawn(7, "Carmona_VzaCon001", 0.0)
            }];
            // He comes into play before the cage's collision is in.
            people.update(&mut physics, &spawns, Vec3::ZERO, None, DT);
            assert!(people.npcs[0].held);
            people.set_unkillable(7, true);
            // Bars 0.25 m apart round 2 m by 2 m, and a roof.
            let thin = 0.03;
            let mut parts = vec![(Vec3::Y * (HIGH + thin), Vec3::new(1.0, thin, 1.0))];
            for k in 0..=8 {
                let o = -1.0 + 0.25 * k as f32;
                for at in [[1.0, o], [-1.0, o], [o, 1.0], [o, -1.0]] {
                    parts.push((
                        Vec3::new(at[0], HIGH * 0.5, at[1]),
                        Vec3::new(thin, HIGH * 0.5, thin),
                    ));
                }
            }
            for (k, (at, half)) in parts.into_iter().enumerate() {
                physics.add_static(
                    StaticKey::Entity(100 + k as u32),
                    &m2_engine::CollisionShape::cuboid(half),
                    at,
                    Quat::IDENTITY,
                );
            }
            physics.step(DT);
            let mut player = Player::new(150.0, 0.0, 0.0, None);
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            let push = m2_engine::durability::BlastPush {
                at: bomb,
                radius: BOMB.0,
                force: 500.0,
            };
            Combat::default().bomb(&mut field, bomb, Some(push));
            let mut rng = m2_game::script_math::EngineRng::default();
            let caged = |p: Vec3| p.x.abs() < 1.0 && p.z.abs() < 1.0 && (-0.1..HIGH).contains(&p.y);
            let (mut limp, mut highest) = (false, 0.0f32);
            for _ in 0..(12.0 / DT) as usize {
                people.casualties_down(&mut rng);
                people.update(&mut physics, &spawns, Vec3::ZERO, None, DT);
                physics.step(DT);
                let n = &people.npcs[0];
                let body = n.watch_body(&physics);
                assert!(caged(body), "bomb {bomb}: out of the cage at {body}");
                limp |= n.ragdoll.is_some();
                highest = highest.max(body.y);
            }
            let him = &people.npcs[0];
            assert!(limp && highest > 1.1, "knocked down and thrown: {highest}");
            assert!(him.ragdoll.is_none() && him.down.is_none(), "up again");
            assert!(caged(him.character.position));
            // She goes past his wake radius, and comes back.
            people.update(&mut physics, &spawns, Vec3::X * 200.0, None, DT);
            assert!(people.npcs.is_empty(), "asleep");
            for _ in 0..60 {
                people.update(&mut physics, &spawns, Vec3::X * 20.0, None, DT);
                physics.step(DT);
            }
            let at = people.npcs[0].character.position;
            assert!(caged(at) && at.y < 0.1, "bomb {bomb}: woke at {at}");
        }
    }

    /// Someone limp is written down where their body is: their position
    /// stands still until they get up.
    #[test]
    fn a_thrown_story_character_is_written_down_where_their_hips_are() {
        let mut physics = crate::npc::tests::ground();
        let mut people = People::default();
        let mut rig = crate::npc::tests::rig();
        let mut nodes = [m2_assets::model::Node::default(); 2];
        nodes[0].name_hash = m2_assets::ragdoll::CHEST;
        nodes[1].name_hash = m2_assets::ragdoll::HIPS;
        rig.skeleton = std::sync::Arc::new(m2_engine::Skeleton::from_nodes(&nodes));
        let mut n = crate::npc::Npc::new(
            0,
            &rig,
            Vec3::ZERO,
            0.0,
            crate::npc::Brain::Post { facing: 0.0 },
            Some(0x42),
        );
        n.held = true;
        people.npcs.push(n);
        people.watch_blast(&physics, Vec3::new(1.0, 0.0, 0.0), 20.0);
        let thrown = [Vec3::new(5.0, 4.5, 0.0), Vec3::new(5.0, 3.9, 0.0)];
        let id = physics.add_ragdoll_named(
            &people.npcs[0].rig.skeleton.name_hashes,
            &[None, Some(0)],
            &thrown.map(Mat4::from_translation),
            None,
            Vec3::ZERO,
        );
        people.npcs[0].ragdoll = Some(id);
        let line = people.npcs[0].watch_line(&physics, false);
        assert_eq!(
            people.npcs[0].watch_body(&physics).round(),
            Vec3::new(5.0, 4.0, 0.0)
        );
        assert!(line.contains("limp hips at [5.00, 3.90, 0.00]"), "{line}");
        assert!(
            line.contains("character position [0.00, 0.00, 0.00]"),
            "{line}"
        );
        let at = std::collections::HashMap::from([(0x42, people.npcs[0].watch_body(&physics))]);
        let due = people.watch.due(0.1, &at);
        assert_eq!(due.len(), 1);
        assert!(
            (due[0].2 - 5.0).abs() < 0.01 && (due[0].3 - 3.0).abs() < 0.01,
            "{due:?}"
        );
    }

    /// A wall between a blast and her stops what its rays can't get
    /// past (0x82292778): with one ray (`Detail` 1) at her chest, all of
    /// it; with none (`Detail` 2), nothing.
    #[test]
    fn a_wall_between_a_blast_and_her_stops_it() {
        let lost = |detail: u32, wall: bool| {
            let mut physics = crate::npc::tests::ground();
            if wall {
                physics.add_static(
                    StaticKey::Entity(77),
                    &m2_engine::CollisionShape::cuboid(Vec3::new(0.2, 3.0, 3.0)),
                    Vec3::new(1.5, 0.0, 0.0),
                    Quat::IDENTITY,
                );
                physics.step(1.0 / 60.0);
            }
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            for _ in 0..usize::from(crate::player::SETTLED) {
                player.update(&physics, crate::player::Intent::default(), 1.0 / 60.0);
            }
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            let mut combat = Combat {
                hp: 120.0,
                max_hp: 120.0,
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let at = field.player.character.position + Vec3::new(3.0, 1.0, 0.0);
            let b = Blast {
                template: 1,
                radius: 7.0,
                damage: 100.0,
                min_damage: 0.0,
                max_force: 0.0,
                key: None,
                detail,
                arc: 0.0,
                parts: None,
            };
            combat.explode_keyed(&mut field, at, Some(b), None);
            120.0 - combat.hp
        };
        assert!(lost(1, false) > 0.0);
        assert_eq!(lost(1, true), 0.0);
        assert!((lost(2, true) - lost(2, false)).abs() < 1e-3 && lost(2, true) > 0.0);
    }

    /// A blast as the 360's data has the hand grenade's: its own, an
    /// `Explosion` of 5 m, and its fragments', a `Bullet` of 12 m, joined as
    /// `weapons.rs` joins them, with the two kept beside it.
    fn grenade_blast() -> Blast {
        let h = m2_assets::name_hash;
        let part = |template, radius, damage, min_damage, key| BlastPart {
            template,
            radius,
            damage,
            min_damage,
            key: Some(h(key)),
            detail: 0,
        };
        Blast {
            template: 0x8000_a5f0,
            radius: 12.0,
            damage: 200.0,
            min_damage: 40.0,
            max_force: 50.0,
            key: Some(h("Explosion")),
            detail: 0,
            arc: 0.0,
            parts: Some([
                part(0x8000_a5f0, 5.0, 160.0, 50.0, "Explosion"),
                part(0x8000_a5f1, 12.0, 200.0, 40.0, "Bullet"),
            ]),
        }
    }

    /// The damage table's `Hero` row as read.
    fn hero_row() -> DamageTable {
        let h = m2_assets::name_hash;
        DamageTable::from_cells(
            vec![h("Hero")],
            vec![0xed05_7225, h("Bullet"), h("Explosion")],
            vec![0.0, 0.25, 0.2],
        )
    }

    /// `act` done to her, standing, with a wall of half sizes `.1` at `.0`
    /// from her feet if given: her health of `hp` lost, whether she
    /// staggers and the `Combat` after it. `act` has her feet's place.
    fn on_her_standing(
        hp: f32,
        clamp: bool,
        wall: Option<(Vec3, Vec3)>,
        act: impl FnOnce(&mut Combat, &mut Field<'_>, Vec3),
    ) -> (f32, bool, Combat) {
        let (mut physics, mut player) = crate::player::tests::stagger_scene();
        let feet = player.character.position;
        if let Some((at, half)) = wall {
            physics.add_static(
                StaticKey::Entity(77),
                &m2_engine::CollisionShape::cuboid(half),
                feet + at,
                Quat::IDENTITY,
            );
            physics.step(1.0 / 60.0);
        }
        let mut combat = Combat {
            hp,
            max_hp: 100.0,
            health_clamp: clamp,
            damage_table: Some(hero_row()),
            ..Combat::default()
        };
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut People::default(),
            vehicles: &mut Vec::new(),
            arsenal: &Arsenal::default(),
            explosives: &mut [],
        };
        act(&mut combat, &mut field, feet);
        (hp - combat.hp, player.staggers_long(), combat)
    }

    /// The grenade's blast `off` from her feet, no wall: what she loses of
    /// 100 and whether she staggers.
    fn grenade_off(off: Vec3) -> (f32, bool) {
        let (lost, staggers, _) = on_her_standing(100.0, false, None, |c, f, feet| {
            c.explode_keyed(f, feet + off, Some(grenade_blast()), None);
        });
        (lost, staggers)
    }

    /// Each of a grenade's two blasts hurts and staggers her by its own
    /// reach and kind. Along a world axis: 10.7, 9.1 and 9.0 m off only the
    /// fragments find her (measured in the original: 10, 12 and 13 lost, no
    /// reaction); 3 m off both do, and the `Explosion` staggers her (by the
    /// rule of 0x824220B0; not measured that near).
    #[test]
    fn a_grenades_fragments_hurt_her_past_its_own_blast_and_never_stagger() {
        for (d, want) in [(10.7, 10.0), (9.1, 12.0), (9.0, 12.5)] {
            let (lost, staggers) = grenade_off(Vec3::Z * d);
            assert!((lost - want).abs() < 0.5, "{d} m: {lost} against {want}");
            assert!(!staggers, "{d} m");
        }
        let (lost, staggers) = grenade_off(Vec3::Z * 3.0);
        // 160 over 5 m at 0.2 and 200 over 12 m at 0.25, 3.1 m off.
        let d = Vec3::new(0.085, 0.825, 2.985).length();
        let want = 32.0 * (1.0 - d / 5.0) + 50.0 * (1.0 - d / 12.0);
        assert!((lost - want).abs() < 0.5, "{lost} against {want}");
        assert!(staggers);
    }

    /// On a diagonal the fragments' search box reaches past their 12 m: at
    /// 16.2 m she takes their least and does not stagger, at 19.2 m nothing
    /// (both as measured in the original, whose bearings are not known).
    #[test]
    fn a_grenades_fragments_find_her_in_the_corner_of_their_box() {
        let diagonal = Vec3::new(1.0, 0.0, 1.0).normalize();
        assert_eq!(grenade_off(diagonal * 16.2), (10.0, false));
        assert_eq!(grenade_off(diagonal * 19.2), (0.0, false));
    }

    /// A known difference, not the original's behaviour: 8.7 m off the
    /// original cost its player 24 and did stagger them, so there its main
    /// blast reached them. By its rule as read it does not, at any bearing,
    /// and nothing read explains it, so ours has the fragments alone
    /// (`docs/fidelity/gaps/grenade-two-blasts.md`).
    #[test]
    fn known_gap_a_grenades_own_blast_misses_her_at_8_7_m() {
        for way in [Vec3::Z, Vec3::new(1.0, 0.0, 1.0).normalize()] {
            let (lost, staggers) = grenade_off(way * 8.7);
            assert!((lost - 13.75).abs() < 0.5, "{lost}");
            assert!(!staggers);
        }
    }

    /// A wall across every ray leaves no hit at all, so neither damage nor
    /// a stagger (0x82292778); a low one across one of the two leaves half
    /// the damage, and the stagger. Both ways a blast reaches her.
    #[test]
    fn a_wall_across_every_ray_keeps_her_from_the_stagger_too() {
        let off = Vec3::new(0.0, 0.05, 3.0);
        let wall = |top: f32| {
            Some((
                Vec3::new(0.0, top * 0.5, 1.5),
                Vec3::new(3.0, top * 0.5, 0.1),
            ))
        };
        let grenade = |c: &mut Combat, f: &mut Field<'_>, feet: Vec3| {
            c.explode_keyed(f, feet + off, Some(grenade_blast()), None);
        };
        let strike = |c: &mut Combat, f: &mut Field<'_>, feet: Vec3| {
            let explosion = m2_assets::name_hash("Explosion");
            let by = (0.2, explosion, None);
            c.harm(f, feet + off, (7.0, 160.0), 50.0, (false, Some(0)), by);
        };
        let took = |wall, strikes: bool| {
            let (lost, staggers, mut c) = on_her_standing(100.0, false, wall, |c, f, feet| {
                if strikes {
                    strike(c, f, feet);
                } else {
                    grenade(c, f, feet);
                }
            });
            (lost, staggers, c.take_hurts().len())
        };
        for strikes in [false, true] {
            let (open, staggers, _) = took(None, strikes);
            assert!(open > 15.0 && staggers, "{open}");
            let (half, staggers, _) = took(wall(0.8), strikes);
            assert!((half - open * 0.5).abs() < 1.0, "{half} of {open}");
            assert!(staggers, "one ray is clear");
            assert_eq!(took(wall(4.0), strikes), (0.0, false, 0));
        }
    }

    /// Both blasts in one step against the health clamp (0x822889F8): each
    /// is held at its floor, she lives and staggers. Without the clamp they
    /// kill her, and she does not stagger.
    #[test]
    fn the_clamp_holds_both_of_a_grenades_blasts() {
        let near = |clamp| {
            on_her_standing(20.0, clamp, None, |c, f, feet| {
                c.explode_keyed(f, feet + Vec3::Z * 3.0, Some(grenade_blast()), None);
            })
        };
        let (_, staggers, c) = near(true);
        assert_eq!(c.hp, CLAMP_FLOOR);
        assert!(c.survival && c.down <= 0.0 && staggers);
        let (_, staggers, c) = near(false);
        assert!(c.hp <= 0.0 && c.down > 0.0 && !staggers);
        assert_eq!(c.tally.downs, 1);
    }

    /// Everyone and everything but her takes the joined blast as before:
    /// keeping its two parts beside it changes nothing for a soldier, a
    /// vehicle or an explosive.
    #[test]
    fn others_take_a_grenades_joined_blast_as_before() {
        let took = |parts: bool| {
            let mut physics = ground();
            let dt = 1.0 / 60.0;
            let mut people = People::default();
            let post = Brain::Post { facing: 0.0 };
            let soldier = Npc::new(0, &rig(), Vec3::new(4.0, 1.0, 0.0), 0.0, post, Some(1));
            people.npcs.push(soldier);
            for _ in 0..30 {
                people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            }
            people.npcs[0].hp = 1000.0;
            let mut tank = crate::scene::tests::parked(None, None);
            let at = Vec3::new(-7.0, 0.1, 0.0);
            tank.id = Some(physics.add_vehicle(&tank.spec, at, 0.0));
            physics.step(dt);
            let mut vehicles = vec![tank];
            let blast = grenade_blast();
            let blast = Blast {
                parts: blast.parts.filter(|_| parts),
                ..blast
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut Player::new(0.0, 0.0, 60.0, None),
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            let mut combat = Combat::default();
            combat.explode_keyed(&mut field, Vec3::Y * 0.1, Some(blast), None);
            (1000.0 - people.npcs[0].hp, vehicles[0].damage)
        };
        let (man, tank) = took(true);
        assert!(man > 100.0 && tank > 50.0, "{man} {tank}");
        assert_eq!((man, tank), took(false));
    }

    // A car's wreck on her: `fx_Explosion_Large` (7 m, 160 to 150, her
    // `Explosion` cell 0.2) and its `Explosion (RPG Frag)` (15 m, 300 to
    // 40, her `Bullet` cell 0.25), each `max(least, damage x falloff)`
    // (0x82291640), come within 6% of every loss Xenia measured.
    // The game's own path for a car's wreck on her: both blasts through
    // `explode_keyed` in one step, as `part_blasts` sets them off.
    #[test]
    fn a_wrecks_two_blasts_through_the_game_hurt_her_as_xenia_measured() {
        let blast = |template, radius, damage, min_damage, max_force, key: &str| Blast {
            template,
            radius,
            damage,
            min_damage,
            max_force,
            key: Some(m2_assets::name_hash(key)),
            detail: 0,
            arc: 0.0,
            parts: None,
        };
        let a = blast(0x8000_5695, 7.0, 160.0, 150.0, 300.0, "Explosion");
        let b = blast(0x8000_a27b, 15.0, 300.0, 40.0, 500.0, "Bullet");
        for (d, seen) in [(2.9, 88.7), (3.21, 85.1), (5.8, 73.2), (6.42, 69.2)] {
            let mut physics = crate::npc::tests::ground();
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            for _ in 0..usize::from(crate::player::SETTLED) {
                player.update(&physics, crate::player::Intent::default(), 1.0 / 60.0);
            }
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            // The damage table's `Hero` row as read: `Explosion` 0.2,
            // `Bullet` 0.25 (and its first column 0).
            let h = m2_assets::name_hash;
            let mut combat = Combat {
                hp: 120.0,
                max_hp: 120.0,
                damage_table: Some(DamageTable::from_cells(
                    vec![h("Hero")],
                    vec![0xed05_7225, h("Bullet"), h("Explosion")],
                    vec![0.0, 0.25, 0.2],
                )),
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            // The blast at her chest height, `d` off across the ground.
            let at = field.player.character.position + Vec3::new(d, 1.0, 0.0);
            combat.explode_keyed(&mut field, at, Some(a), a.key);
            combat.explode_keyed(&mut field, at, Some(b), b.key);
            let lost = 120.0 - combat.hp;
            eprintln!("{d} m: lost {lost}");
            assert!(
                (lost - seen).abs() <= seen * 0.06,
                "{d} m: {lost} against {seen}"
            );
        }
    }

    #[test]
    fn a_wrecks_two_blasts_hurt_her_as_xenia_measured() {
        use m2_engine::durability::blast_damage;
        for (d, seen) in [
            (2.9, 88.7),
            (3.21, 85.1),
            (3.8, 86.4),
            (5.8, 73.2),
            (5.9, 74.6),
            (6.42, 69.2),
        ] {
            let hit = blast_damage(160.0, 150.0, 7.0, d) * 0.2
                + blast_damage(300.0, 40.0, 15.0, d) * 0.25;
            assert!(
                (hit - seen).abs() <= seen * 0.06,
                "{d} m: {hit} against {seen}"
            );
        }
    }

    // Put out of a car sunk under her (Xenia: 120 -> 19.6): 100 of her
    // health, heard as a hurt with no direction; with no clamp on, no
    // floor (0x822889F8).
    #[test]
    fn sinking_puts_her_out_100_down() {
        let mut c = Combat {
            hp: 120.0,
            ..Combat::default()
        };
        c.sank_out();
        assert_eq!(c.hp, 20.0);
        assert_eq!(c.take_hurts(), vec![(SANK_OUT, None)]);
        c.hp = 30.0;
        assert!(!c.sank_dead);
        c.sank_out();
        assert_eq!(c.hp, 0.0);
        assert!(c.sank_dead);
        // The scripts' clamp on (as they set it): Jennifer, 100 of 100,
        // stops at its floor, 3, as Xenia's run did.
        let mut c = Combat {
            hp: 100.0,
            max_hp: 100.0,
            health_clamp: true,
            ..Combat::default()
        };
        c.sank_out();
        assert_eq!(c.hp, CLAMP_FLOOR);
        assert_eq!(CLAMP_FLOOR, 3.0);
    }

    // Without the scripts she heals as the hero script heals her: nothing
    // for 7.5 s, then 3% of what she is missing a tick, ticks
    // max(2.5 / amount, 0.3) s apart.
    #[test]
    fn she_heals_as_the_hero_script_heals_her() {
        let mut c = Combat {
            hp: 10.0,
            max_hp: 100.0,
            ..Combat::default()
        };
        let dt = 1.0 / 60.0;
        let mut ticks = Vec::new();
        for k in 1..=(20.0f32 / dt).round() as usize {
            let before = c.hp;
            c.quiet += dt;
            c.heal(false, dt);
            if c.hp > before {
                ticks.push((k as f32 * dt, c.hp - before));
            }
        }
        // The first at 7.5 s: 2.7 of the 90 missing.
        let (t0, a0) = ticks[0];
        assert!((t0 - 7.5).abs() < 0.02, "{t0}");
        assert!((a0 - 2.7).abs() < 1e-3, "{a0}");
        // The next 2.5 / 2.7 = 0.93 s on.
        let (t1, a1) = ticks[1];
        assert!((t1 - t0 - 2.5 / 2.7).abs() < 0.02, "{}", t1 - t0);
        assert!((a1 - 87.3 * 0.03).abs() < 1e-3);
        // In a seat twice the share; near full at least 1, 8.3 s apart.
        let mut s = Combat {
            hp: 10.0,
            max_hp: 100.0,
            quiet: 8.0,
            ..Combat::default()
        };
        s.heal(true, dt);
        assert!((s.hp - 15.4).abs() < 1e-3);
        let mut n = Combat {
            hp: 90.0,
            max_hp: 100.0,
            quiet: 8.0,
            ..Combat::default()
        };
        n.heal(false, dt);
        assert_eq!(n.hp, 91.0);
        assert!((n.heal_wait - 2.5 / 0.3).abs() < 1e-3);
        // A hit starts the wait again; in survival mode it is 4 s.
        let mut v = Combat {
            hp: 5.0,
            max_hp: 100.0,
            quiet: 4.1,
            survival: true,
            ..Combat::default()
        };
        v.heal(false, dt);
        assert!(v.hp > 5.0);
        v.quiet = 0.0;
        let hp = v.hp;
        v.heal(false, dt);
        assert_eq!(v.hp, hp);
    }

    // Put out after sitting quiet past the regen delay, she does not heal
    // on the next step: the sinking is a hit, and her quiet time starts
    // again from it (q760 read 3.42, Xenia 3.00).
    #[test]
    fn sinking_starts_her_quiet_time_again() {
        let mut c = Combat {
            hp: 100.0,
            max_hp: 100.0,
            health_clamp: true,
            quiet: REGEN_AFTER + 1.0,
            ..Combat::default()
        };
        c.sank_out();
        assert_eq!(c.quiet, 0.0);
        assert_eq!(c.hp, CLAMP_FLOOR);
    }

    #[test]
    fn three_hits_a_frame_are_heard_those_that_damage_most() {
        let h = |round: u32| Hit {
            at: Vec3::ZERO,
            round,
            kind: 0,
            struck: Struck::Person(0),
            cell: None,
        };
        let heard = heard_hits(vec![(h(1), 0.25), (h(2), 1.0), (h(3), 0.0), (h(4), 0.5)]);
        let order: Vec<u32> = heard.iter().map(|(h, _)| h.round).collect();
        assert_eq!(order, [2, 4, 1]);
    }

    #[test]
    fn three_contacts_a_frame_are_heard_those_of_most_mass() {
        let c = |vehicle: usize, mass: f32| Contact {
            vehicle,
            met: Met::Vehicle(9),
            at: Vec3::ZERO,
            normal: Vec3::X,
            closing: 1.0,
            mass,
            damaging: false,
        };
        let heard = heard_contacts(vec![c(0, 1000.0), c(1, 30000.0), c(2, 500.0), c(3, 2000.0)]);
        let order: Vec<usize> = heard.iter().map(|c| c.vehicle).collect();
        assert_eq!(order, [1, 3, 0]);
    }

    // The emplaced MG's turret (its record's limits and speeds, bones
    // straight up a stick): she looks off to her right and up; it turns
    // there at 120 degrees a second, tilts by the spring, and stops at its
    // 90 and 30 degrees,
    // for a gun placed facing west.
    #[test]
    fn a_manned_guns_turret_follows_her_look_at_its_pace() {
        use m2_engine::anim::{Local, Skeleton};
        let at = |y: f32| Local {
            translation: Vec3::new(0.0, y, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: vec![1, 0xc9f1_61f3, 0x5e99_f424],
            parents: vec![None, Some(0), Some(1)],
            rest: vec![at(0.0), at(0.5), at(0.75)],
            inverse_bind: vec![Mat4::IDENTITY; 3],
        };
        let record = m2_engine::seats::TurretRecord {
            name: 0x2afe_1fa8,
            bone_yaw: Some(0xc9f1_61f3),
            bone_pitch: Some(0x5e99_f424),
            yaw: (-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2),
            yaw_speed: 2.0943952,
            pitch: (-0.34906584, std::f32::consts::FRAC_PI_6),
            pitch_speed: 2.0943952,
        };
        let aimer = m2_engine::vehicle::Aimer::of_skeleton(record, &skeleton).unwrap();
        let mut t = MannedTurret {
            rest: skeleton.model_matrices(&skeleton.rest_pose()),
            aimer,
            aim: (0.0, 0.0),
            pitch_rate: 0.0,
            hardpoint: None,
        };
        let west = -std::f32::consts::FRAC_PI_2;
        // Placed facing west (-x); she looks north (+z), well up: that is
        // a turn to her right of 90 degrees.
        let look = Vec3::new(0.0, 1.0, 1.0).normalize();
        let (yaw, pitch) = turret_angles(look, west);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{yaw}");
        assert!((pitch - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        let nodes = t.step(look, west, 0.25);
        assert!((t.aim.0 - 2.0943952 * 0.25).abs() < 1e-5);
        // The tilt springs toward its 30 (the 360's pitch spring).
        assert!(t.aim.1 > 0.0 && t.aim.1 < std::f32::consts::FRAC_PI_6);
        assert_eq!(nodes.len(), 3);
        for _ in 0..10 {
            t.step(look, west, 0.25);
        }
        assert!((t.aim.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(
            (t.aim.1 - std::f32::consts::FRAC_PI_6).abs() < 1e-5,
            "tilt stops at 30"
        );
        // Looking 120 degrees to its right, past its 90: it stays there.
        let past = west + 2.0943952;
        t.step(Vec3::new(past.sin(), 0.0, past.cos()), west, 1.0);
        assert!(
            (t.aim.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "{:?}",
            t.aim
        );
    }
    /// The tally counts every round she fires, the launcher's and an
    /// emplaced gun's among them.
    #[test]
    fn every_round_she_fires_is_counted() {
        let f = Fired {
            rifle: 3,
            rockets: 1,
            grenades: 2,
            lobbed: 6,
            manned: 4,
        };
        assert_eq!(f.total(), 16);
        assert_eq!(Fired::default().total(), 0);
    }

    /// PmcCon033's M101A1: its hardpoint node on the turning bone, 4 m
    /// ahead of the gun at rest, goes round with the turret; at rest it is
    /// where the model has it.
    #[test]
    fn a_turned_guns_hardpoint_turns_with_it() {
        use m2_engine::anim::{Local, Skeleton};
        let at = |t: Vec3| Local {
            translation: t,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        // Root, yaw bone, pitch bone, the hardpoint 4 m ahead and 1.28 m up
        // of the pitch bone.
        let skeleton = Skeleton {
            name_hashes: vec![1, 0x7707_65e4, 0xcc0e_3f83, 0xb148_6ef3],
            parents: vec![None, Some(0), Some(1), Some(2)],
            rest: vec![
                at(Vec3::ZERO),
                at(Vec3::ZERO),
                at(Vec3::new(0.0, 1.28, 0.0)),
                at(Vec3::new(0.0, 0.0, 4.14)),
            ],
            inverse_bind: vec![Mat4::IDENTITY; 4],
        };
        let record = m2_engine::seats::TurretRecord {
            name: 0x0121_2327,
            bone_yaw: Some(0x7707_65e4),
            bone_pitch: Some(0xcc0e_3f83),
            yaw: (-std::f32::consts::PI, std::f32::consts::PI),
            yaw_speed: 0.17453292,
            pitch: (-0.17453292, 1.2217305),
            pitch_speed: 0.17453292,
        };
        let aimer = m2_engine::vehicle::Aimer::of_skeleton(record, &skeleton).unwrap();
        let place = Vec3::new(2753.5, -14.0, -742.0);
        let mut t = MannedTurret {
            rest: skeleton.model_matrices(&skeleton.rest_pose()),
            aimer,
            aim: (0.0, 0.0),
            pitch_rate: 0.0,
            hardpoint: Some((3, place, Quat::IDENTITY)),
        };
        let rest = t.hardpoint().unwrap();
        assert!(
            rest.distance(place + Vec3::new(0.0, 1.28, 4.14)) < 1e-3,
            "{rest}"
        );
        // Turned half round: the hardpoint is 4.14 m the other way.
        t.aim = (std::f32::consts::PI, 0.0);
        let back = t.hardpoint().unwrap();
        assert!((back.z - (place.z - 4.14)).abs() < 1e-3, "{back}");
        assert!((back.y - (place.y + 1.28)).abs() < 1e-3);
        // The 11-27 diagnostic run: laid along her seat camera, which looks
        // down 0.5 rad, the barrel sits at its -10 degree limit; laid on
        // the shot's way (-109.4 degrees round, +0.9 up) it gets there.
        let dir = |yaw: f32, pitch: f32| {
            Vec3::new(
                yaw.sin() * pitch.cos(),
                pitch.sin(),
                yaw.cos() * pitch.cos(),
            )
        };
        let (yaw, up) = ((-109.42421f32).to_radians(), 0.908687f32.to_radians());
        t.aim = (0.0, 0.0);
        for _ in 0..200 {
            t.step(dir(yaw, -0.5), 0.0, 0.1);
        }
        assert!((t.aim.1.to_degrees() + 10.0).abs() < 1e-3, "{:?}", t.aim);
        for _ in 0..200 {
            t.step(dir(yaw, up), 0.0, 0.1);
        }
        assert!(
            (t.aim.0 - yaw).abs() < 1e-3 && (t.aim.1 - up).abs() < 1e-3,
            "{:?}",
            t.aim
        );
    }

    use crate::npc::tests::{ground, rig};
    use crate::npc::{Brain, Npc};

    #[test]
    fn a_part_spent_launcher_reloads_from_what_is_stored() {
        // 2 of 6 loaded, 10 stored: 6 loaded, 6 stored.
        let r = Rounds {
            clip: 2,
            stored: 10,
        };
        assert_eq!(topped_up(r, 6), Some(Rounds { clip: 6, stored: 6 }));
        // 2 loaded and 1 stored: 3 loaded.
        let r = Rounds { clip: 2, stored: 1 };
        assert_eq!(topped_up(r, 6), Some(Rounds { clip: 3, stored: 0 }));
        // Full, or nothing stored: no reload.
        assert_eq!(topped_up(Rounds { clip: 6, stored: 4 }, 6), None);
        assert_eq!(topped_up(Rounds { clip: 2, stored: 0 }, 6), None);
    }

    #[test]
    fn a_blow_rights_a_vehicle_on_its_side_in_front_of_her() {
        // Upright, leaning on a slope, on its side, on its roof.
        assert!(!overturned(Vec3::Y));
        assert!(!overturned(Vec3::new(0.5, 0.86, 0.0)));
        assert!(overturned(Vec3::X));
        assert!(overturned(-Vec3::Y));
        // A jeep 1 m from its middle to its side lying 2 m ahead of her is
        // in the low box (its far edge 1.3 m out); behind her or 2.5 m off
        // it isn't.
        let (feet, b) = (Vec3::ZERO, &m2_engine::melee::LOW);
        assert!((box_reach(b) - 1.3).abs() < 1e-6);
        assert!(within_bash(b, feet, 0.0, Vec3::new(0.0, 0.5, 2.0), 1.0));
        assert!(!within_bash(b, feet, 0.0, Vec3::new(0.0, 0.5, -2.0), 1.0));
        assert!(!within_bash(b, feet, 0.0, Vec3::new(0.0, 0.5, 3.0), 1.0));
    }

    #[test]
    fn rounds_striking_the_world_throw_up_their_surfaces_impact() {
        let mut physics = Physics::new();
        let v = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(-5.0, 0.0, 5.0),
        ];
        let metal = m2_assets::name_hash("METAL");
        let floor =
            m2_engine::CollisionShape::mesh_of(&v, &[[0, 2, 1], [0, 3, 2]], &[metal; 2]).unwrap();
        physics.add_static(StaticKey::Cell(3), &floor, Vec3::ZERO, Quat::IDENTITY);
        let bare = m2_engine::CollisionShape::mesh(&v, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        physics.add_static(
            StaticKey::Cell(4),
            &bare,
            Vec3::new(20.0, 0.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let mut combat = Combat::default();
        let from = Vec3::new(0.0, 2.0, 0.0);
        let key = combat.strike_world(&physics, from, Vec3::NEG_Y, 2.0);
        assert_eq!(key, Some(StaticKey::Cell(3)));
        let shown = |c: &Combat| match &c.game_fx.last().unwrap().template {
            FxTemplate::Name(n) => n.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(shown(&combat), "global_particle_impact_bullet_metal");
        // Just short of the floor, off its face.
        assert!((combat.game_fx[0].at.y - IMPACT_BACK).abs() < 1e-4);
        // Ground that says nothing throws up the generic impact.
        combat.strike_world(&physics, from + Vec3::X * 20.0, Vec3::NEG_Y, 2.0);
        assert_eq!(shown(&combat), m2_engine::surface::GENERIC_IMPACT);
        assert_eq!(combat.impacts, (1, 1));
    }

    /// A pose standing side-on, as the game's aim clip does: the rifle
    /// (right hand to left) points along +x while the body faces +z.
    fn side_on() -> Rig {
        let local = |x: f32, y: f32| m2_engine::anim::Local {
            translation: Vec3::new(x, y, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: vec![1, 2, 3, RIGHT_HAND, LEFT_HAND],
            parents: vec![None, Some(0), Some(1), Some(2), Some(2)],
            rest: vec![
                local(0.0, 0.0),
                local(0.0, 1.0),
                local(0.0, 0.3),
                local(0.0, 0.3),
                local(0.5, 0.3),
            ],
            inverse_bind: vec![Mat4::IDENTITY; 5],
        };
        let mut r = rig();
        r.upper = Some(vec![false, false, true, true, true].into());
        r.layers = Some(std::sync::Arc::new(
            m2_engine::partition::Layering::from_mask(&[false, false, true, true, true]),
        ));
        r.skeleton = std::sync::Arc::new(skeleton);
        r.two_handed = true;
        r
    }

    #[test]
    fn an_aimed_rifle_points_where_she_looks() {
        let mut r = side_on();
        let barrel = |r: &Rig| {
            let (nodes, _) = r.posed();
            (nodes[4].w_axis - nodes[3].w_axis).truncate().normalize()
        };
        assert!(barrel(&r).abs_diff_eq(Vec3::X, 1e-4));
        // Ahead: the whole body turns, as she stands to aim.
        r.aim_along(0.0, Some(Vec3::Z));
        assert!(barrel(&r).abs_diff_eq(Vec3::Z, 1e-4), "{}", barrel(&r));
        // Ahead and up: the rise is made at the waist.
        let up = Vec3::new(0.0, 1.0, 1.0).normalize();
        r.aim_along(0.0, Some(up));
        assert!(barrel(&r).abs_diff_eq(up, 1e-3), "{}", barrel(&r));
        // Not aiming, nothing turns.
        r.two_handed = false;
        assert!(barrel(&r).abs_diff_eq(Vec3::X, 1e-4));
    }

    #[test]
    fn her_rifle_drops_a_soldier_and_alerts_the_rest() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        for (x, z) in [(0.0, 12.0), (3.0, 30.0)] {
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(x, 1.0, z),
                std::f32::consts::PI,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
        }
        for _ in 0..3 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            player.update(&physics, Default::default(), dt);
        }
        assert!(player.landed && people.npcs.iter().all(|n| n.landed));
        // Crosshair on the near soldier's chest.
        let chest = people.npcs[0].chest();
        player.aim_crosshair_at(chest);
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        // A VZ soldier's `Health` of 100 takes 17 carbine rounds of 6 (no
        // template here, so no `HeroMultiplier`).
        people.npcs[0].hp = m2_engine::ai::AiProfile::default().health;
        for _ in 0..600 {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, fire, dt);
            if !people.npcs[0].alive {
                break;
            }
        }
        assert!(!people.npcs[0].alive);
        assert_eq!(combat.hits, 17);
        assert!(people.npcs[1].alert, "gunfire within 60 m alerts");
        assert!(
            combat
                .take_sounds()
                .iter()
                .all(|s| matches!(s, Sound::Shot { .. }))
        );
    }

    // 0x82296940: a rocket striking a person deals its own `Damage` to
    // them by their row's `Rocket` cell (`Human` 2 in the PC table),
    // and a soldier's isn't to her account.
    #[test]
    fn a_rocket_s_own_damage_goes_to_the_person_it_struck() {
        let h = m2_assets::name_hash;
        for army in [false, true] {
            let mut physics = ground();
            let mut player = Player::new(0.0, 0.0, -20.0, None);
            let mut people = People::default();
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 1.0, 10.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
            people.npcs[0].hp = 100.0;
            let arsenal = Arsenal::default();
            let mut vehicles = Vec::new();
            let mut combat = Combat {
                damage_table: Some(DamageTable::from_cells(
                    vec![h("Human")],
                    vec![0xed05_7225, h("Rocket")],
                    vec![0.0, 2.0],
                )),
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.rocket_strikes(
                &mut field,
                super::DirectHit {
                    from: Vec3::new(0.0, 2.0, 0.0),
                    dir: Vec3::Z,
                    d: 10.0,
                    who: Some(0),
                    damage: 30.0,
                    key: Some(h("Rocket")),
                    owner: None,
                    army,
                },
            );
            let n = &people.npcs[0];
            assert_eq!(n.hp, 40.0, "30 x the Human row's Rocket 2");
            assert_eq!(n.hurt_by_her, !army);
        }
    }

    // A `Fire Damage (Large)` (2 m, 10 to 150 a second) burns her and a
    // soldier standing in it, from their nearest points, a second's worth
    // in a second; one 5 m off is spared; once its life is up it burns
    // no more (0x8220D160).
    #[test]
    fn a_fire_burns_those_standing_in_it() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.5, 0.0, 0.0, None);
        let mut people = People::default();
        for x in [0.0, 5.0] {
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(x, 0.0, 1.0),
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
        }
        for n in &mut people.npcs {
            n.hp = 1000.0;
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let large = m2_engine::fire::FireTemplate {
            ignitor: m2_engine::fire::Ignitor {
                radius: 2.0,
                least: 10.0,
                most: 150.0,
            },
            life: Some((1.0, 0.0)),
        };
        combat
            .ignitors
            .start(7, &large, Vec3::new(0.0, 1.0, 0.0), None, None, 0.5);
        (combat.hp, combat.max_hp) = (1000.0, 1000.0);
        let (her, his, far) = (combat.hp, people.npcs[0].hp, people.npcs[1].hp);
        for _ in 0..60 {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, Trigger::default(), dt);
        }
        // One word about the fire, and no `Damage` of hers (its speaker is
        // the fire, 0x822882C0); 885 of her 1000 health is stage 5 still.
        assert_eq!(combat.take_remarks(), [Remark::Fire]);
        // Her line from feet to head passes 0.5 m from the fire: 115 a
        // second; his 1 m: 80 (no table: all of it).
        let took = |a: f32, b: f32| a - b;
        assert!(
            (took(her, combat.hp) - 115.0).abs() < 4.0,
            "{}",
            took(her, combat.hp)
        );
        assert!((took(his, people.npcs[0].hp) - 80.0).abs() < 4.0);
        assert_eq!(people.npcs[1].hp, far);
        // Its life up a step later.
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut field, Trigger::default(), dt);
        assert!(combat.ignitors.areas.is_empty());
    }

    /// Each stage her health falls past is remarked on once, as a step
    /// finds it; mending says nothing.
    #[test]
    fn a_step_remarks_on_health_falling_past_a_stage() {
        use m2_engine::chatter_lines::{NEARLY_DEAD, WORN};
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat {
            max_hp: 1000.0,
            ..Default::default()
        };
        let mut at = |hp: f32| {
            combat.hp = hp;
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, Trigger::default(), 1.0 / 60.0);
            combat.take_remarks()
        };
        assert_eq!(at(1000.0), []);
        assert_eq!(at(800.0), []);
        assert_eq!(at(700.0), [Remark::Worn(WORN)]);
        assert_eq!(at(690.0), []);
        assert_eq!(at(1000.0), []);
        assert_eq!(at(300.0), [Remark::Worn(WORN)]);
        assert_eq!(at(100.0), [Remark::Worn(NEARLY_DEAD)]);
    }

    /// A soldier's blow is heard on what it reaches: her, or the enemy of
    /// another army he goes for; one that reaches nobody is not.
    #[test]
    fn a_soldiers_blow_is_heard_on_whom_it_strikes() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        for (z, army) in [(1.0, "Vza"), (1.8, "Oil")] {
            let post = Brain::Post { facing: 0.0 };
            let about = std::f32::consts::PI;
            let mut n = Npc::new(0, &rig(), Vec3::Z * z, about, post, Some(1));
            n.faction = Some(army);
            people.npcs.push(n);
        }
        people.set_relations([(("Vza", "Oil"), -80.0)].into_iter().collect());
        let mut blow = |player: &mut Player, people: &mut People| {
            let mut field = Field {
                physics: &mut physics,
                player,
                people,
                vehicles: &mut Vec::new(),
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.npc_melee(&mut field, 0);
            let blows = combat.blows.drain(..);
            blows.map(|b| (b.at, b.struck)).collect::<Vec<_>>()
        };
        let from = Vec3::new(0.0, 1.0, 1.0);
        assert_eq!(blow(&mut player, &mut people), [(from, Struck::Her)]);
        player.character.position = Vec3::Z * -9.0;
        assert_eq!(blow(&mut player, &mut people), []);
        // Turned about, on the other army's soldier.
        people.npcs[0].facing = 0.0;
        people.npcs[0].foe_at = Some(Vec3::Z * 1.8);
        assert!(people.enemies(0, 1), "two armies at war");
        let struck = blow(&mut player, &mut people);
        assert_eq!(struck, [(from, Struck::Person(1))]);
    }

    #[test]
    fn a_bash_drops_the_soldier_ahead_and_goes_low_at_a_crate() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        // One just ahead of her, one behind past the 2 m she turns to
        // (the 360 turns her to the nearest within it).
        for z in [1.2, -2.5] {
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 1.0, z),
                std::f32::consts::PI,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
        }
        for _ in 0..3 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            player.update(&physics, Default::default(), dt);
        }
        assert!(player.landed);
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let mut step = |combat: &mut Combat,
                        physics: &mut Physics,
                        player: &mut Player,
                        people: &mut People,
                        melee: bool| {
            let mut field = Field {
                physics,
                player,
                people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(
                &mut field,
                Trigger {
                    melee,
                    ..Trigger::default()
                },
                dt,
            );
        };
        // Two blows a second apart (with no clip, each lands at once).
        for k in 0..60 {
            step(
                &mut combat,
                &mut physics,
                &mut player,
                &mut people,
                k % 60 == 0,
            );
        }
        assert!(people.npcs[0].alive, "one blow hurts");
        for k in 0..60 {
            step(&mut combat, &mut physics, &mut player, &mut people, k == 0);
        }
        assert!(!people.npcs[0].alive, "two drop him");
        assert!(people.npcs[1].alive && people.npcs[1].hp >= 100.0);
        assert_eq!(combat.hits, 2);
        // Each blow that landed is heard as him being struck, where she is.
        let struck: Vec<_> = combat.blows.drain(..).map(|b| b.struck).collect();
        assert_eq!(struck, [Struck::Person(0); 2]);
        // A crate on the ground ahead of her knees, below her chest: the
        // blow goes low and strikes it.
        people.npcs.clear();
        physics.add_static(
            StaticKey::Entity(7),
            &m2_engine::CollisionShape::cuboid(Vec3::new(0.5, 0.4, 0.5)),
            player.character.position.with_y(0.4) + Vec3::Z * 1.4,
            Quat::IDENTITY,
        );
        physics.step(dt);
        step(&mut combat, &mut physics, &mut player, &mut people, true);
        let s = combat.struck.first().copied().expect("struck");
        assert_eq!(s.key, Some(StaticKey::Entity(7)));
        assert!(s.at.y < 0.8 && s.damage >= 100.0, "{s:?}");
        assert_eq!(
            combat.blows.iter().map(|b| b.struck).collect::<Vec<_>>(),
            [Struck::Static(Some(StaticKey::Entity(7)), 0)]
        );
        // What it wears of the world is the struck row's `MeleeBash` cell
        // itself (0x8222B2E8): a blow of one.
        assert_eq!((s.round, s.kind), (1.0, m2_assets::name_hash("MeleeBash")));
    }

    // With the damage table, a blow hurts by the row's `MeleeBash` cell:
    // a `Human` takes a thousand times it (one blow drops him), a boss's
    // row (`cab45462`) nothing.
    #[test]
    fn a_bash_hurts_by_the_damage_table() {
        let (human, boss) = (m2_assets::name_hash("Human"), 0xcab4_5462);
        let mut data = vec![0u8; 0x48];
        let mut put = |v: u32| data.extend_from_slice(&v.to_le_bytes());
        put(2);
        put(1);
        put(human);
        put(boss);
        put(m2_assets::name_hash("MeleeBash"));
        put(1000.0f32.to_bits());
        put(0.0f32.to_bits());
        for (modifier, dies) in [(None, true), (Some(boss), false)] {
            let mut physics = ground();
            let dt = 1.0 / 60.0;
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            let mut people = People::default();
            let mut n = Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 1.0, 1.2),
                std::f32::consts::PI,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.ai.modifier = modifier;
            people.npcs.push(n);
            for _ in 0..3 {
                people.update(&mut physics, &[], Vec3::ZERO, None, dt);
                player.update(&physics, Default::default(), dt);
            }
            let arsenal = Arsenal::default();
            let mut vehicles = Vec::new();
            let mut combat = Combat {
                damage_table: m2_engine::tuning::DamageTable::parse(&data),
                ..Combat::default()
            };
            for k in 0..30 {
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                let trigger = Trigger {
                    melee: k == 0,
                    ..Trigger::default()
                };
                combat.step(&mut field, trigger, dt);
            }
            assert_eq!(combat.hits, 1);
            assert_eq!(!people.npcs[0].alive, dies);
            if !dies {
                assert_eq!(people.npcs[0].hp, 100.0);
            }
        }
    }

    // `Object.SetUnkillable` (the PMC's support planes): the 360's damage
    // code (0x822889F8) never takes its health below 1; let go, it can be
    // wrecked again.
    #[test]
    fn an_unkillable_vehicle_is_hurt_but_not_wrecked() {
        let mut physics = ground();
        let spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning {
            health: Some(200.0),
            ..m2_engine::tuning::VehicleTuning::default()
        });
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut v = ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: Some(id),
            wrecked: false,
            guid: Some(0x4000_0010),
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
        let most = v.most_health();
        let mut combat = Combat::default();
        combat.unkillable.insert(0x4000_0010);
        // The armies' hurt is not hers; hers is, and burning down keeps
        // whose it was.
        combat.blame = Blame::NotHers;
        combat.hurt_vehicle(&mut physics, &mut v, 0, 1.0);
        assert!(!combat.hurt_by_her.contains(&id));
        combat.blame = Blame::Hers;
        combat.hurt_vehicle(&mut physics, &mut v, 0, most * 0.5 - 1.0);
        assert!(combat.hurt_by_her.contains(&id));
        combat.blame = Blame::Keep;
        combat.hurt_vehicle(&mut physics, &mut v, 0, 0.0);
        assert!(combat.hurt_by_her.contains(&id));
        combat.blame = Blame::Hers;
        assert!((v.damage - most * 0.5).abs() < 1e-3, "hurt");
        combat.hurt_vehicle(&mut physics, &mut v, 0, most * 10.0);
        assert!(!v.wrecked);
        assert!((most - v.damage - crate::npc::UNKILLABLE_FLOOR).abs() < 1e-3);
        combat.unkillable.clear();
        // Held invincible by a hijack's scripts it takes nothing.
        combat.hijack_vehicle = Some(0);
        combat.hurt_vehicle(&mut physics, &mut v, 0, most * 10.0);
        assert!(!v.wrecked);
        combat.hijack_vehicle = None;
        combat.hurt_vehicle(&mut physics, &mut v, 0, 5.0);
        assert!(v.wrecked);
    }

    // The vehicle sinking under her is a hit too: none while either
    // scripts' host holds her invincible.
    #[test]
    fn sinking_does_not_hurt_her_held_invincible() {
        for hijack in [false, true] {
            let mut combat = Combat {
                invincible: !hijack,
                hijack_invincible: hijack,
                ..Combat::default()
            };
            combat.sank_out();
            assert_eq!(combat.hp, combat.max_hp);
            assert!(!combat.sank_dead);
        }
        let mut combat = Combat::default();
        combat.sank_out();
        assert!(combat.hp < combat.max_hp);
    }

    /// Rounds gone after each second of ten, the trigger held on an
    /// emplaced gun (`manned`) or a gunship's machine gun of `rate`
    /// shots a minute with `clip` rounds, the frames taking `frames`
    /// seconds in turn.
    fn held_for_ten_seconds(manned: bool, rate: f32, clip: u32, frames: &[f32]) -> Vec<u32> {
        let mut time = 0.0;
        let mut ends = Vec::new();
        let steps: Vec<_> = (frames.iter().cycle())
            .map_while(|&dt| {
                if ends.len() == 10 {
                    return None;
                }
                time += dt;
                if time >= ends.len() as f32 + 1.0 {
                    ends.push(());
                }
                Some((dt, true, false, 0, ends.len()))
            })
            .collect();
        let gone = rounds_gone(
            manned,
            rate,
            clip,
            steps.iter().map(|s| (s.0, s.1, s.2, s.3)),
        );
        (1..=10)
            .map(|n| gone[steps.iter().position(|s| s.4 == n).unwrap()].0[0])
            .collect()
    }

    /// The rounds gone from a gunship's two weapons (an emplaced gun's and
    /// 0, `manned`) after each of `steps`: seconds, fire held, aim held,
    /// where the weapon switch stands. Each weapon fires `rate` a minute
    /// from a clip of `clip`. The bool: whether a round left that frame.
    fn rounds_gone(
        manned: bool,
        rate: f32,
        clip: u32,
        steps: impl Iterator<Item = (f32, bool, bool, usize)>,
    ) -> Vec<([u32; 2], bool)> {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut weapon = gun(1, clip, false);
        weapon.rate_of_fire = rate;
        let mut combat = Combat::default();
        let mut vehicles = Vec::new();
        if manned {
            combat.manned = Some(crate::mounted_gun_check::manned(1, weapon, 3));
        } else {
            let mut heli = gunship(0.0);
            for (k, m) in (1..).zip(&mut heli.spec.armed) {
                m.nodes = vec![None];
                m.weapon = weapon.clone();
                m.weapon.template = k;
            }
            heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0));
            vehicles.push(heli);
            player.driving = Some(0);
            player.seated = true;
        }
        let (mut people, arsenal) = (People::default(), Arsenal::default());
        let mut gone: Vec<([u32; 2], bool)> = Vec::new();
        for (dt, fire, aim, switch) in steps {
            let held = Trigger {
                fire,
                aim,
                ..Trigger::default()
            };
            combat.vehicle_gun = switch;
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, held, dt);
            let now = match &combat.manned {
                Some(m) => [clip - m.rounds, 0],
                None => [0, 1].map(|k| clip - vehicles[0].seat_rounds(0, k).unwrap().1),
            };
            let before = gone.last().map_or([0; 2], |g| g.0);
            gone.push((now, now != before));
        }
        gone
    }

    /// A vehicle seat's second weapon keeps its rate too, held on the aim
    /// button or on fire with the switch on it; and the wait it carries is
    /// its own: with fire long held on the first weapon, its first two
    /// rounds are a full gap apart.
    #[test]
    fn a_seats_second_weapon_keeps_its_rate_and_saves_up_no_round() {
        let dt = 1.0 / 60.0;
        for (fire, aim, switch) in [(false, true, 0), (true, false, 1), (true, true, 1)] {
            let steps = (0..600).map(|_| (dt, fire, aim, switch));
            let n = rounds_gone(false, 450.0, 300, steps).last().unwrap().0;
            assert_eq!(n[0], 0);
            assert!((75..=76).contains(&n[1]), "{n:?}: {fire} {aim} {switch}");
        }
        // Two seconds of the first weapon, then the second as well, by the
        // aim button or the switch: 7 or 8 frames of 60 to a round.
        for (aim, switch) in [(true, 0), (false, 1)] {
            let steps = (0..160).map(|k| {
                let second = k >= 120;
                (dt, true, second && aim, if second { switch } else { 0 })
            });
            let gone = rounds_gone(false, 450.0, 300, steps);
            let at = |n: u32| gone.iter().position(|g| g.0[1] == n).unwrap();
            assert_eq!(at(1), 120, "at once");
            assert!(
                (7..=9).contains(&(at(2) - at(1))),
                "{} {aim}",
                at(2) - at(1)
            );
        }
    }

    /// She takes an emplaced gun with fire still down from an empty rifle:
    /// it fires at its rate, not the shots of the time before.
    #[test]
    fn an_emplaced_gun_taken_with_fire_held_saves_up_no_round() {
        let (mut physics, arsenal) = (ground(), Arsenal::default());
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        let mut people = People::default();
        let mut combat = Combat {
            rifle_rounds: Rounds { clip: 0, stored: 0 },
            ..Combat::default()
        };
        for k in 0..121 {
            if k == 120 {
                let mut weapon = gun(1, 50, false);
                weapon.rate_of_fire = 200.0;
                combat.manned = Some(crate::mounted_gun_check::manned(1, weapon, 3));
            }
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let fire = Trigger {
                fire: true,
                ..Trigger::default()
            };
            combat.step(&mut field, fire, 1.0 / 60.0);
        }
        assert_eq!(combat.manned.map(|m| m.rounds), Some(49));
    }

    /// Playtest item 5: a mounted gun fires as many rounds a minute as its
    /// record says, at any frame rate and an uneven one, and stops at its
    /// clip. The records are the 360's: the grenade launcher's 200 a minute
    /// and 50 rounds, the heavy machine gun's 450 and 300.
    #[test]
    fn a_mounted_gun_keeps_its_records_rate_at_any_frame_rate() {
        let frames: [&[f32]; 5] = [
            &[1.0 / 60.0],
            &[1.0 / 30.0],
            &[1.0 / 24.0],
            &[1.0 / 144.0],
            &[0.011, 0.034, 0.017, 0.052],
        ];
        for (rate, clip) in [(200.0, 50), (450.0, 300)] {
            for frames in frames {
                for manned in [true, false] {
                    let gone = held_for_ten_seconds(manned, rate, clip, frames);
                    for (s, n) in (1..).zip(&gone) {
                        let due = s as f32 * rate / 60.0;
                        assert!(
                            (*n as f32 - due).abs() <= 1.6,
                            "{n} rounds of {due} after {s} s, {rate} a minute, frames {frames:?}, manned {manned}"
                        );
                    }
                }
            }
        }
        for manned in [true, false] {
            let gone = held_for_ten_seconds(manned, 450.0, 50, &[1.0 / 60.0]);
            assert!(gone[5] < 50, "{gone:?}");
            assert_eq!(gone[6..], [50; 4], "empty, manned {manned}");
        }
    }

    /// Playtest item 31: the driver of a jeep whose gun is its gunner's has
    /// no weapon: a pull there fires nothing, the gunner's fires.
    #[test]
    fn a_gun_jeeps_driver_fires_nothing_and_its_gunner_fires() {
        let mut db = gun_templates(&[
            ("Jeep Gun", 1, Some(600.0), true),
            ("Tank (Full)", 2, Some(45.0), true),
        ]);
        db.arms.weapons.insert(1, gun(1, 300, false));
        let shots = |kind: &str, label: &str, model: u32, seat: usize| {
            let mut physics = ground();
            let mut v = crate::scene::tests::parked(None, None);
            v.spec = from_templates(&db, kind, label, model);
            v.id = Some(physics.add_vehicle(&v.spec, Vec3::new(0.0, 0.1, 0.0), 0.0));
            let fires = v.seat_fires(seat);
            let mut vehicles = vec![v];
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            player.driving = Some(0);
            player.seated = true;
            let (mut people, arsenal) = (People::default(), Arsenal::default());
            let mut combat = Combat {
                seat,
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let fire = Trigger {
                fire: true,
                ..Trigger::default()
            };
            combat.step(&mut field, fire, 1.0 / 60.0);
            (fires, !combat.sounds.is_empty())
        };
        assert_eq!(shots("car", "Jeep Gun", 1, 0), (false, false), "driver");
        assert_eq!(shots("car", "Jeep Gun", 1, 1), (true, true), "gunner");
        assert_eq!(shots("car", "Jeep Gun", 1, NO_GUN), (false, false));
        assert_eq!(shots("tank", "Tank (Full)", 2, 0), (true, true), "a tank's");
    }

    /// Synthetic templates, no game data: (name, model, its main gun's
    /// shots a minute if it has a tuning with one, whether it links a
    /// weapon).
    pub(crate) fn gun_templates(rows: &[(&str, u32, Option<f32>, bool)]) -> m2_engine::Templates {
        use m2_engine::tuning::{GunTuning, VehicleTuning};
        let mut db = m2_engine::Templates::default();
        for (id, &(name, model, rate, links)) in (0x8000_0001..).zip(rows) {
            let info = m2_engine::TemplateInfo {
                model: Some(model),
                vehicle: Some(m2_engine::VehicleKind::Car),
                engine: None,
                person: false,
                human: false,
            };
            db.by_name.insert(name.to_ascii_lowercase(), info);
            db.names.insert(id, name.to_owned());
            if let Some(rate_of_fire) = rate {
                let gun = Some(GunTuning {
                    weapon: 1,
                    rate_of_fire,
                    rounds: 9,
                    velocity: 72.0,
                    max_velocity: 72.0,
                    gravity_scale: 0.0,
                    flash: None,
                    sound_bank: None,
                });
                let tuning = VehicleTuning {
                    gun,
                    ..VehicleTuning::default()
                };
                db.tuning.insert(id, tuning);
            }
            if links {
                // A tank's driver fires its gun, a jeep's gunner its own.
                let seat = match name.starts_with("Tank") {
                    true => "seat_driver",
                    false => "seat_gunner",
                };
                let mount = m2_engine::weapons::Mount {
                    link: 1,
                    weapon: 1,
                    hardpoint: 3,
                };
                let armament = m2_engine::weapons::Armament {
                    mounts: vec![mount],
                    seats: vec![(m2_assets::name_hash(seat), vec![1])],
                    ..Default::default()
                };
                db.arms.armaments.insert(id, armament);
            }
        }
        db
    }

    /// A vehicle of `kind` with a muzzle, labelled `label` on `model`,
    /// tuned and armed from `db` as the scene does it.
    pub(crate) fn from_templates(
        db: &m2_engine::Templates,
        kind: &str,
        label: &str,
        model: u32,
    ) -> m2_engine::VehicleSpec {
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = kind.to_owned();
        spec.label = label.to_owned();
        spec.model = model;
        let tuning = db.tuning_for(label, model);
        db.arm(spec.tuned(tuning))
    }

    /// What one press of fire (or aim, `coax`) in `spec` leaves: shells in
    /// flight, shots heard, and whether a gun is reloading.
    fn press_fire(spec: &m2_engine::VehicleSpec, coax: bool) -> (usize, bool, bool) {
        let mut physics = ground();
        let id = physics.add_vehicle(spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut vehicles = vec![crate::scene::tests::parked(None, None)];
        vehicles[0].spec = spec.clone();
        vehicles[0].id = Some(id);
        let mut player = Player::new(500.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.vehicle_fire(&mut field, 0, coax);
        (
            combat.projectiles.len(),
            !combat.sounds.is_empty(),
            combat.reload > 0.0 || combat.mg_reload > 0.0,
        )
    }

    /// [`press_fire`] of a vehicle that fired nothing.
    const NOTHING: (usize, bool, bool) = (0, false, false);

    /// A vehicle with a muzzle whose templates link it no weapon fires no
    /// stand-in from either button; one with a main gun of its own fires
    /// that alone; one no template describes keeps the stand-in.
    #[test]
    fn a_vehicle_whose_template_links_no_weapon_fires_no_stand_in() {
        let db = gun_templates(&[
            ("Softtop", 1, None, false),
            ("Main Gun", 2, Some(60.0), false),
        ]);
        let press = |label: &str, model: u32, coax: bool| {
            press_fire(&from_templates(&db, "tank", label, model), coax)
        };
        for coax in [false, true] {
            assert_eq!(press("Softtop", 1, coax), NOTHING, "{coax}");
            // A texture's label on a model whose variants were read.
            assert_eq!(press("vz_veh_softtop", 1, coax), NOTHING, "{coax}");
        }
        // No template read at all: the stand-in, as before.
        assert_ne!(press("vz_veh_other", 3, true), NOTHING);
        // A main gun of its own still fires, with no machine gun beside it.
        assert_eq!(press("Main Gun", 2, false).0, 1);
        assert_eq!(press("Main Gun", 2, true), NOTHING);
    }

    /// A soft-top and a gun jeep on one model: neither the soft-top (which
    /// has no tuning of its own here) nor a jeep labelled by its texture
    /// fires the gun of the tuning it borrows, be it a machine gun or slow
    /// enough to count as a cannon. The gun jeep fires, and so does a tank
    /// labelled by its texture, though one variant of it has no weapon.
    #[test]
    fn a_jeep_fires_no_gun_borrowed_with_its_models_tuning() {
        for rate in [600.0, 60.0] {
            let db = gun_templates(&[
                ("Jeep Gun", 1, Some(rate), true),
                ("Jeep Softtop", 1, None, false),
                ("Tank (Driver)", 2, Some(45.0), true),
                ("Tank (Bare)", 2, None, false),
                ("Tank (Full)", 2, Some(45.0), true),
            ]);
            for label in ["vz_veh_jeep", "Jeep Softtop"] {
                let borrowed = db.tuning_for(label, 1).and_then(|t| t.gun);
                assert!(borrowed.is_some(), "{label} borrows no gun to drop");
                let jeep = from_templates(&db, "car", label, 1);
                assert!(jeep.muzzle.is_some());
                assert!(!jeep.has_gun() && !jeep.cannon(), "{label} {rate}");
                for coax in [false, true] {
                    assert_eq!(press_fire(&jeep, coax), NOTHING, "{label} {rate} {coax}");
                }
            }
            let armed = from_templates(&db, "car", "Jeep Gun", 1);
            assert!(!armed.gunless());
            assert_ne!(press_fire(&armed, false), NOTHING, "{rate}");
            let tank = from_templates(&db, "tank", "vz_veh_tank", 2);
            assert_eq!(tank.tuning.gun.map(|g| g.rate_of_fire), Some(45.0));
            assert_eq!(press_fire(&tank, false).0, 1);
            assert_ne!(press_fire(&tank, true), NOTHING);
        }
    }

    /// What the satellite bomb's blast does to a vehicle `d` m off, whole
    /// (health 1e6) or wrecked by it (health 10): its velocity right after.
    fn bomb_throws(d: f32, health: f32, push: bool) -> Vec3 {
        let mut physics = ground();
        let spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning {
            health: Some(health),
            ..m2_engine::tuning::VehicleTuning::default()
        });
        let id = physics.add_vehicle(&spec, Vec3::new(d, 0.1, 0.0), 0.0);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        let mut player = Player::new(500.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        let at = Vec3::ZERO;
        // The satellite bomb's reach, and the `Explosive` schema's default
        // `MaxForce` (0x823EF9F0, 500) as the push.
        let push = push.then_some(m2_engine::durability::BlastPush {
            at,
            radius: BOMB.0,
            force: 500.0,
        });
        combat.bomb(&mut field, at, push);
        physics.vehicle_velocity(id)
    }

    /// From the 360 code: a blast pushes every vehicle in its reach by its
    /// `MaxForce` (0x8215C560 -> 0x8215CBC8), whole or wrecked by it; a
    /// wreck has its death launch and nothing more (the alpha's own throw
    /// of 4 m/s out and 6 m/s up times its nearness is gone).
    #[test]
    fn a_bomb_pushes_every_vehicle_in_reach_whole_or_wrecked() {
        for d in [2.0, 5.0, 10.0, 18.0] {
            let whole = bomb_throws(d, 1e6, true);
            let wreck = bomb_throws(d, 10.0, true);
            eprintln!(
                "bomb {d} m: whole level {:.2} up {:.2}; wreck level {:.2} up {:.2}",
                whole.with_y(0.0).length(),
                whole.y,
                wreck.with_y(0.0).length(),
                wreck.y
            );
            // Pushed away from the bomb, whole too.
            assert!(whole.x > 0.1, "{d}: {whole}");
            // Without its push, the wreck has only its death launch.
            let launch = bomb_throws(d, 10.0, false);
            assert!(
                launch.length() > 0.0 && wreck.x > launch.x,
                "{d}: {wreck} {launch}"
            );
        }
        // Past its reach, nothing.
        assert_eq!(bomb_throws(BOMB.0 + 5.0, 1e6, true), Vec3::ZERO);
    }

    #[test]
    fn a_bombs_fires_burn_on_the_ground_under_a_gate() {
        let mut physics = ground();
        // A gate 15 m high (a state layer's) and a house 6 m high.
        let wall = |half: Vec3| m2_engine::CollisionShape::cuboid(half);
        physics.add_static(
            StaticKey::Entity(7),
            &wall(Vec3::new(10.0, 7.5, 2.0)),
            Vec3::new(0.0, 7.5, 0.0),
            Quat::IDENTITY,
        );
        physics.add_static(
            StaticKey::Object(3),
            &wall(Vec3::new(4.0, 3.0, 4.0)),
            Vec3::new(40.0, 3.0, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let on = |at: Vec3| ground_under(&physics, at).map(|g| (g.y * 10.0).round() / 10.0);
        assert_eq!(on(Vec3::new(1.0, 15.0, 0.5)), Some(0.0));
        assert_eq!(on(Vec3::new(40.0, 6.0, 0.0)), Some(6.0));
        assert_eq!(on(Vec3::new(80.0, 2.0, 0.0)), Some(0.0));
    }

    #[test]
    fn a_slung_weapon_hangs_down_her_back() {
        // Her back as she stands facing +z, her right to -x.
        let (right, up) = (Vec3::NEG_X, Vec3::Y);
        // A carbine 0.85 m long, its barrel along +z from its grip, its
        // stock 0.3 m behind.
        let muzzle = Vec3::new(0.0, 0.05, 0.5);
        let (lo, hi) = (Vec3::new(-0.04, -0.15, -0.3), Vec3::new(0.04, 0.08, 0.55));
        let point = Vec3::new(-0.1, 1.4, -0.14);
        let at = slung_at(muzzle, (lo, hi), point, (right, up), 0, HANG_DOWN).unwrap();
        let barrel = (at.transform_point3(muzzle) - at.transform_point3(Vec3::ZERO)).normalize();
        // Nearly straight down, its muzzle toward her left hip.
        assert!(barrel.y < -0.95 && barrel.dot(right) < 0.0, "{barrel}");
        // From the base of her neck down past her hips, all of it behind
        // her.
        let corners: Vec<Vec3> = (0..8)
            .map(|k| {
                let pick = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                at.transform_point3(Vec3::new(
                    pick(1, lo.x, hi.x),
                    pick(2, lo.y, hi.y),
                    pick(4, lo.z, hi.z),
                ))
            })
            .collect();
        let top = corners.iter().map(|c| c.y).fold(f32::MIN, f32::max);
        let bottom = corners.iter().map(|c| c.y).fold(f32::MAX, f32::min);
        assert!(top > 1.5 && top < 1.6, "{top}");
        assert!(bottom > 0.6 && bottom < 0.8, "{bottom}");
        assert!(corners.iter().all(|c| c.z < point.z - 0.02), "{corners:?}");
        // On her left the same way, its top to her left.
        let left = slung_at(
            muzzle,
            (lo, hi),
            point + Vec3::X * 0.2,
            (right, up),
            1,
            HANG_DOWN,
        )
        .unwrap();
        assert!(left.transform_vector3(Vec3::Y).dot(right) < -0.9);
        assert!(at.transform_vector3(Vec3::Y).dot(right) > 0.9);
    }

    #[test]
    fn the_launcher_hangs_muzzle_up_across_her_back() {
        // Her back as she stands facing +z, her right to -x.
        let (right, up) = (Vec3::NEG_X, Vec3::Y);
        // A launcher 0.8 m long, its barrel along +z.
        let muzzle = Vec3::new(0.0, 0.05, 0.5);
        let (lo, hi) = (Vec3::new(-0.06, -0.15, -0.3), Vec3::new(0.06, 0.1, 0.5));
        let point = Vec3::new(-0.1, 1.4, -0.14);
        let at = slung_at(muzzle, (lo, hi), point, (right, up), 0, HANG_LAUNCHER).unwrap();
        let tip = at.transform_point3(muzzle);
        let barrel = at.transform_vector3(Vec3::Z).normalize();
        // Muzzle up toward her right shoulder, about 22 degrees off
        // straight up on a back standing straight.
        let off = barrel.y.clamp(-1.0, 1.0).acos().to_degrees();
        assert!(
            barrel.dot(right) > 0.0 && (20.0..25.0).contains(&off),
            "{barrel} {off}"
        );
        // Its muzzle above the attach point, and on her right.
        assert!(tip.y > point.y + 0.35 && tip.y < point.y + 0.6, "{tip}");
        assert!(tip.dot(right) > point.dot(right), "{tip}");
        assert!(
            at.transform_point3(Vec3::new(0.0, 0.0, -0.3)).z < point.z,
            "behind her"
        );
    }

    #[test]
    fn a_new_hero_holds_the_weapons_in_his_own_hands() {
        // Two skeletons with the hands, attach points, back and neck at
        // different nodes, as Jennifer's and Mattias's have.
        let rig_of = |names: Vec<u32>| {
            let n = names.len();
            let mut r = rig();
            r.skeleton = std::sync::Arc::new(Skeleton {
                name_hashes: names,
                parents: (0..n).map(|i| i.checked_sub(1)).collect(),
                rest: vec![
                    m2_engine::anim::Local {
                        translation: Vec3::ZERO,
                        rotation: Quat::IDENTITY,
                        scale: Vec3::ONE,
                    };
                    n
                ],
                inverse_bind: vec![Mat4::IDENTITY; n],
            });
            r
        };
        let hers = rig_of(vec![1, RIGHT_HAND, RIGHT_ATTACH, LEFT_HAND, SPINE, NECK]);
        let [back_right, back_left] = BACK_ATTACH;
        let his = rig_of(vec![
            1,
            2,
            3,
            SPINE,
            NECK,
            LEFT_HAND,
            4,
            RIGHT_HAND,
            RIGHT_ATTACH,
            back_right,
            back_left,
        ]);
        let mut arsenal = Arsenal::default();
        arsenal.add(
            "m4",
            crate::npc::tests::empty_model(),
            (Vec3::Z, None),
            Some(&hers),
        );
        assert_eq!((arsenal.hand, arsenal.attach), (Some(1), Some(2)));
        arsenal.rehold(&his);
        assert_eq!((arsenal.hand, arsenal.attach), (Some(7), Some(8)));
        assert_eq!(arsenal.back, [Some(9), Some(10)]);
        assert_eq!((arsenal.spine, arsenal.neck), (Some(3), Some(4)));
        // Drawn at his right hand's attach point, not at the node hers
        // was (his left hand's neighbour).
        let nodes: Vec<Mat4> = (0..11)
            .map(|i| Mat4::from_translation(Vec3::X * i as f32))
            .collect();
        let w = arsenal.carbine.as_ref().unwrap();
        let at = arsenal
            .in_hand(
                w,
                Mat4::IDENTITY,
                &nodes,
                (arsenal.hand, arsenal.attach),
                false,
            )
            .unwrap();
        assert_eq!(at.w_axis.x, 8.0);
    }

    // A soldier's rocket leaves his launcher's fire node as he holds it
    // (0x8227F698); with no launcher model to hold, from over his shoulder.
    #[test]
    fn a_soldiers_rocket_leaves_his_launchers_muzzle() {
        let post = crate::npc::Brain::Post { facing: 0.0 };
        let mut n = crate::npc::Npc::new(
            0,
            &crate::npc::tests::rig(),
            Vec3::new(3.0, 0.0, 4.0),
            0.0,
            post,
            Some(1),
        );
        n.hand = Some(0);
        let l = crate::npc::tests::soldier_launcher();
        assert_eq!(l.model, None);
        let shoulder = n.chest() + Vec3::Y * 0.4;
        assert_eq!(
            super::npc_launcher_muzzle(&Arsenal::default(), &n, &l),
            shoulder
        );
        let arsenal = Arsenal {
            rpg: Some(WeaponModel {
                model: crate::npc::tests::empty_model(),
                muzzle: Vec3::Z * 0.8,
                eject: None,
                grip: Mat4::IDENTITY,
                grip_hand: None,
                grip_front: None,
                carry: None,
                hang: HANG_DOWN,
                round: Vec::new(),
            }),
            ..Arsenal::default()
        };
        // Carried in his right hand at (0.3, 1.2, 0.1) on his body,
        // turned to face +x: the muzzle 0.8 m along the hand's own +z.
        let body = Mat4::from_rotation_translation(
            m2_math::glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(3.0, 0.0, 4.0),
        );
        let nodes = [Mat4::from_translation(Vec3::new(0.3, 1.2, 0.1))];
        let held = super::Held {
            body,
            nodes: &nodes,
            grip: (Some(0), None),
            two_handed: true,
        };
        let from = super::launcher_muzzle(&arsenal, None, &held).expect("held");
        let want = body.transform_point3(Vec3::new(0.3, 1.2, 0.9));
        assert!(from.distance(want) < 1e-5, "{from} {want}");
        // A model the arsenal lacks: the RPG's stands in.
        assert_eq!(
            super::launcher_muzzle(&arsenal, Some(0x1234), &held),
            Some(from)
        );
        assert_eq!(
            super::launcher_muzzle(&Arsenal::default(), None, &held),
            None
        );
    }

    // Held in both hands, the barrel runs from the rear hand to the front
    // one as they are posed now, whatever the aim's grip was fitted to,
    // with the grip where it sits in the rear hand.
    /// The RPG's model as the install has it: its rocket on a node under
    /// the round's hardpoint, which is hidden while the clip is empty;
    /// a gun with no such node keeps all of itself.
    #[test]
    fn a_launchers_round_is_the_nodes_under_its_hardpoint() {
        let rpg = [
            (0x076b_ed6b, None),
            (ROUND_HARDPOINT, Some(0)),
            (0x3df6_aa10, Some(1)),
            (EJECT, Some(0)),
        ];
        assert_eq!(beneath(&rpg, ROUND_HARDPOINT), [false, false, true, false]);
        let rifle = [(0xfcea_d398, None), (EJECT, Some(0))];
        assert!(beneath(&rifle, ROUND_HARDPOINT).is_empty());
        // A loop in the parents ends.
        assert!(beneath(&[(1, Some(1))], ROUND_HARDPOINT).is_empty());
    }

    #[test]
    fn both_hands_point_the_barrel_from_rear_to_front() {
        let w = WeaponModel {
            model: crate::npc::tests::empty_model(),
            muzzle: Vec3::Z,
            eject: None,
            // As fitted to an aim pose: barrel along +z from the hand.
            grip: Mat4::IDENTITY,
            grip_hand: Some(0),
            grip_front: Some((1, Vec3::new(0.0, -0.05, 0.0))),
            carry: None,
            hang: HANG_DOWN,
            round: Vec::new(),
        };
        // Running: the front hand low and to her left of the rear one.
        let nodes = [
            Mat4::from_translation(Vec3::new(0.2, 1.0, 0.1)),
            Mat4::from_translation(Vec3::new(-0.2, 0.8, 0.4)),
        ];
        let at = Arsenal::default()
            .in_hand(&w, Mat4::IDENTITY, &nodes, (Some(0), None), true)
            .unwrap();
        let barrel = at.transform_vector3(Vec3::Z).normalize();
        let want = (Vec3::new(-0.2, 0.8, 0.4) - Vec3::new(0.2, 1.0, 0.1)).normalize();
        assert!(barrel.distance(want) < 1e-5, "{barrel} against {want}");
        assert!(at.w_axis.truncate().distance(Vec3::new(0.2, 0.95, 0.1)) < 1e-5);
    }

    #[test]
    fn her_back_runs_up_her_spine() {
        // Her bind pose (the rig round 98 listed), facing +z: the attach
        // points high behind her spine, which runs up to her neck.
        let arsenal = Arsenal {
            back: [Some(0), Some(1)],
            spine: Some(2),
            neck: Some(3),
            ..Arsenal::default()
        };
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let nodes = [
            at(-0.084, 1.396, -0.186),
            at(0.084, 1.396, -0.186),
            at(0.0, 1.065, -0.025),
            at(0.0, 1.547, -0.053),
        ];
        let body = Mat4::from_translation(Vec3::new(5.0, 2.0, 0.0));
        let (point, (right, up)) = arsenal.back_at(body, &nodes, 0).unwrap();
        assert!(
            point.distance(Vec3::new(4.916, 3.396, -0.186)) < 1e-4,
            "{point}"
        );
        assert!(right.normalize().dot(Vec3::NEG_X) > 0.999, "{right}");
        // Up, leaning back no more than her spine does (not the 26
        // degrees from her lower spine to the attach points).
        let up = up.normalize();
        assert!(up.y > 0.99 && up.z < 0.0, "{up}");
        // A weapon slung there hangs behind her, not by her side.
        let muzzle = Vec3::new(0.0, 0.05, 0.5);
        let bounds = (Vec3::new(-0.04, -0.15, -0.3), Vec3::new(0.04, 0.08, 0.55));
        let slung = slung_at(muzzle, bounds, point, (right, up), 0, HANG_DOWN).unwrap();
        let lower = slung.transform_point3(muzzle);
        assert!(lower.z < -0.15 && lower.y < 3.0, "{lower}");
        // The short one's top at the base of her neck; a long one (the
        // RPG's 1.28 m) reaches further down, and up no higher than her
        // head.
        let long = (Vec3::new(-0.05, -0.15, -0.5), Vec3::new(0.05, 0.15, 0.78));
        let raised = slung_at(muzzle, long, point, (right, up), 0, HANG_DOWN).unwrap();
        let (short, longer) = (heights(slung, bounds), heights(raised, long));
        assert!(
            (short.1 - (point.y + SLUNG_TOP)).abs() < 0.02,
            "{short:?} {point}"
        );
        assert!(
            longer.0 < short.0 - 0.1 && longer.1 < short.1 + 0.2,
            "{short:?} {longer:?}"
        );
        assert!(
            (longer.0 - (point.y - SLUNG_FLOOR)).abs() < 0.02,
            "{longer:?} {point}"
        );
    }

    /// The lowest and highest a model's box `(lo, hi)` reaches placed by
    /// `m`.
    fn heights(m: Mat4, (lo, hi): (Vec3, Vec3)) -> (f32, f32) {
        box_corners(m, (lo, hi))
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.y), b.max(c.y)))
    }

    /// A model's box `(lo, hi)`'s corners placed by `m`.
    fn box_corners(m: Mat4, (lo, hi): (Vec3, Vec3)) -> Vec<Vec3> {
        (0..8)
            .map(|k| {
                let pick = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                m.transform_point3(Vec3::new(
                    pick(1, lo.x, hi.x),
                    pick(2, lo.y, hi.y),
                    pick(4, lo.z, hi.z),
                ))
            })
            .collect()
    }

    #[test]
    fn a_slung_weapon_hangs_along_its_length_whatever_its_muzzle() {
        // An RPG as round 99 had it: 1.28 m long down its z, its muzzle
        // marker well above that line (the line from its grip to the
        // marker runs 20 degrees off its length), on her right.
        let (right, up) = (Vec3::NEG_X, Vec3::Y);
        let muzzle = Vec3::new(0.0, 0.22, 0.6);
        let bounds = (Vec3::new(-0.055, -0.15, -0.5), Vec3::new(0.055, 0.15, 0.78));
        let point = Vec3::new(-0.084, 1.396, -0.186);
        let at = slung_at(muzzle, bounds, point, (right, up), 0, HANG_DOWN).unwrap();
        // Its length straight down her back but for the lean, its muzzle
        // end down.
        let along = at.transform_vector3(Vec3::Z);
        assert!(along.y < -0.98, "{along}");
        // Across her back no wider than the lean takes it (round 99's
        // spread 0.9 m from her left to her right), right of her spine.
        let across: Vec<f32> = box_corners(at, bounds)
            .iter()
            .map(|c| c.dot(right))
            .collect();
        let (least, most) = across
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(most - least < 0.55, "{least} {most}");
        assert!(least + most > 0.0, "{least} {most}");
        // Up to about the top of her head, no higher (round 100's stood
        // 0.3 m over it), and down to just past her knee, not her shin.
        let (bottom, top) = heights(at, bounds);
        assert!(bottom > 0.35 && top > 1.6 && top < 1.75, "{bottom} {top}");
    }

    #[test]
    fn the_weapons_she_carries_but_doesnt_hold_hang_on_her_back() {
        let mut combat = Combat::default();
        // The first contract's start: the carbine alone, up.
        combat.carbine_only();
        assert_eq!(combat.slung(true), [None, None]);
        // The crate's grenade launcher, up: the carbine on her back.
        combat.equip(Weapon::GrenadeLauncher, 18);
        assert_eq!(combat.slung(true), [Some(Weapon::Rifle), None]);
        // The carbine up again: the launcher on her back, on her right as
        // the carbine was.
        combat.weapon = Weapon::Rifle;
        assert_eq!(combat.slung(true), [Some(Weapon::GrenadeLauncher), None]);
        // The designator in her hands: both.
        assert_eq!(
            combat.slung(false),
            [Some(Weapon::Rifle), Some(Weapon::GrenadeLauncher)]
        );
    }

    /// A damage table of `rows` by `columns` (name hashes) and their
    /// cells, as the archive's asset lays it out.
    fn damage_table(rows: &[&str], columns: &[&str], cells: &[f32]) -> DamageTable {
        let mut d = vec![0u8; 0x48];
        d.extend((rows.len() as u32).to_le_bytes());
        d.extend((columns.len() as u32).to_le_bytes());
        for k in rows.iter().chain(columns) {
            d.extend(m2_assets::name_hash(k).to_le_bytes());
        }
        for c in cells {
            d.extend(c.to_bits().to_le_bytes());
        }
        DamageTable::parse(&d).expect("a table")
    }

    /// A car dropped from `height` m onto the ground, the winch's mark
    /// on it or not; its crashes with the ground, (closing, damage), and
    /// what is left of the mark.
    fn drop_car(height: f32, marked: bool) -> (Vec<(f32, f32)>, Option<f32>, f32) {
        use m2_engine::tuning::VehicleTuning;
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        // No wheels: it lands on its hull.
        let spec = m2_engine::VehicleSpec {
            wheels: Vec::new(),
            tracked: false,
            ..crate::npc::tests::tank(VehicleTuning {
                key: Some(m2_assets::name_hash("Car")),
                ..VehicleTuning::default()
            })
        };
        let mass = spec.mass;
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, height, 0.0), 0.0);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        let mut combat = Combat {
            // The car's row: 1 of `Terrain`.
            damage_table: Some(damage_table(&["Car"], &["Any", "Terrain"], &[0.0, 1.0])),
            ..Combat::default()
        };
        if marked {
            combat.mark_dropped(id);
        }
        let terrain = m2_assets::name_hash("Terrain");
        let key_of = |k: StaticKey| matches!(k, StaticKey::Cell(_)).then_some(terrain);
        let mut crashes = Vec::new();
        for _ in 0..180 {
            physics.step(dt);
            for (_, _, closing, damage) in combat.world_crashes(&mut physics, &mut vehicles, key_of)
            {
                crashes.push((closing, damage));
            }
        }
        (crashes, combat.crash_scale.get(&id).copied(), mass)
    }

    // 0x82195FF8 / 0x82162BB8: the winch's mark makes the first landing's
    // crash 120 x as big, then is gone.
    #[test]
    fn a_car_the_winch_let_go_of_lands_120_times_as_hard_once() {
        // Dropped 0.3 m unmarked: under the damage table's 1, nothing.
        let (plain, _, mass) = drop_car(0.3, false);
        assert!(plain.iter().all(|&(_, d)| d == 0.0), "{plain:?}");
        // Marked, the same landing is a crash 120 x as big.
        let (marked, left, _) = drop_car(0.3, true);
        let (c, damage) = *marked.first().expect("it never landed hard");
        assert!(c > 1.0, "{c}");
        let size = 120.0 * m2_engine::durability::crash_size(mass, 0.0, c);
        let want = m2_engine::durability::crash_damage(size, 1.0);
        assert!(
            want > 1.0 && (damage - want).abs() < want * 1e-3,
            "{damage} {want}"
        );
        // Once: the mark is gone and no later meeting is scaled.
        assert_eq!(left, None);
        for &(_, d) in &marked[1..] {
            assert_eq!(d, 0.0);
        }
    }

    #[test]
    fn a_vehicle_driven_into_a_wall_takes_the_crash_by_the_wall_s_key() {
        use m2_engine::tuning::VehicleTuning;
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let wall = StaticKey::Object(3);
        physics.add_static(
            wall,
            &m2_engine::CollisionShape::cuboid(Vec3::new(6.0, 3.0, 0.5)),
            Vec3::new(0.0, 3.0, 12.0),
            m2_math::glam::Quat::IDENTITY,
        );
        let spec = crate::npc::tests::tank(VehicleTuning {
            key: Some(m2_assets::name_hash("Car")),
            ..VehicleTuning::default()
        });
        let mass = spec.mass;
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        let mut combat = Combat {
            // The car's row: nothing of `Any`, 2 of `Terrain`, 3 of a
            // `Building`.
            damage_table: Some(damage_table(
                &["Car"],
                &["Any", "Terrain", "Building"],
                &[0.0, 2.0, 3.0],
            )),
            ..Combat::default()
        };
        let building = m2_assets::name_hash("Building");
        let terrain = m2_assets::name_hash("Terrain");
        let key_of = |k: StaticKey| match k {
            StaticKey::Cell(_) => Some(terrain),
            k if k == wall => Some(building),
            _ => None,
        };
        // Settling onto the ground hurts nothing.
        for _ in 0..90 {
            physics.step(dt);
            for (_, _, _, damage) in combat.world_crashes(&mut physics, &mut vehicles, key_of) {
                assert_eq!(damage, 0.0);
            }
        }
        assert_eq!(vehicles[0].damage, 0.0);
        let up = physics.vehicle_velocity(id).y;
        physics.set_vehicle_velocity(id, Vec3::new(0.0, up, 15.0));
        let mut hit = None;
        for _ in 0..120 {
            physics.step(dt);
            let closing = physics.vehicle_velocity_before(id).z;
            for (i, key, c, damage) in combat.world_crashes(&mut physics, &mut vehicles, key_of) {
                if key == wall {
                    hit = Some((i, c, damage, closing));
                }
            }
            if hit.is_some() {
                break;
            }
        }
        let (i, closing, damage, before) = hit.expect("it never met the wall");
        assert_eq!(i, 0);
        assert!(
            (closing - before).abs() < 1.0 && closing > 10.0,
            "{closing}"
        );
        // The size from its mass and a fixed body's, times the
        // building's 3, a hundredth of it.
        let size = m2_engine::durability::crash_size(mass, 0.0, closing);
        let want = m2_engine::durability::crash_damage(size, 3.0);
        assert!(
            want > 1.0 && (damage - want).abs() < 1e-3,
            "{damage} {want}"
        );
        assert!((vehicles[0].damage - damage).abs() < 1e-3);
        // Held against it, it is not hurt again.
        for _ in 0..30 {
            physics.step(dt);
            let again = combat.world_crashes(&mut physics, &mut vehicles, key_of);
            assert!(again.iter().all(|c| c.1 != wall), "{again:?}");
        }
    }

    #[test]
    fn a_soldier_throws_as_the_360_solves_it() {
        // The solve itself, at a pull its 17 m/s reaches 20 m under.
        let gravity = m2_engine::physics::WORLD_GRAVITY;
        let feet = Vec3::ZERO;
        let land = |from: Vec3, v: Vec3, y: f32| {
            // Where it comes down to height `y`.
            let a = -0.5 * gravity;
            let t = (-v.y - (v.y * v.y - 4.0 * a * (from.y - y)).sqrt()) / (2.0 * a);
            from + v * t + Vec3::Y * (a * t * t)
        };
        // 22 m off on the flat: from his eye at 15 + 12/30 x 5 = 17 m/s,
        // the low arc, 2 m short of her.
        let her = Vec3::new(0.0, 0.0, 22.0);
        let (from, v) = soldier_lob(feet, her, Vec3::ZERO, gravity);
        assert_eq!(from, Vec3::Y * THROW_EYE);
        // (The distance is from his eye: 22.04 m.)
        assert!((v.length() - 17.0).abs() < 0.02, "{v:?}");
        // The game check's line (PR body: "m/s as the 360 solves it").
        assert!(throw_line(from, her, v).ends_with("at 17.0 m/s as the 360 solves it"));
        let to = her - from;
        let aim = from + to.normalize() * (to.length() - THROW_SHORT);
        assert!((land(from, v, aim.y) - aim).length() < 0.05);
        let (_, high) = lob_velocities(from, aim, v.length(), gravity).unwrap();
        assert!(v.y < high.y, "low arc on the flat");
        // The spread moves the mark.
        let (_, spread) = soldier_lob(feet, her, Vec3::X * 1.5, gravity);
        assert!((land(from, spread, aim.y) - (aim + Vec3::X * 1.5)).length() < 0.05);
        // 6 m up on a roof 12 m off: at her, and high if its flight is
        // short enough.
        let roof = Vec3::new(0.0, 7.5, 12.0);
        let (_, up) = soldier_lob(feet, roof, Vec3::ZERO, gravity);
        assert!((land(from, up, roof.y) - roof).length() < 0.05);
    }

    // What wrecks a vehicle says whose wreck it is, and a wreck alone is
    // nothing she remarks on (playtest of 2026-12-29, 44: a line at every
    // car that blew up).
    #[test]
    fn a_wreck_is_hers_only_if_the_hit_was() {
        for (blame, hers) in [(Blame::Hers, true), (Blame::NotHers, false)] {
            let mut physics = ground();
            let mut v = crate::hijack::tests::truck(0x50, &[]);
            v.id = Some(physics.add_vehicle(&v.spec, Vec3::new(0.0, 0.1, 0.0), 0.0));
            v.spec.tuning.health = Some(200.0);
            let mut combat = Combat {
                blame,
                ..Combat::default()
            };
            combat.hurt_vehicle(&mut physics, &mut v, 0, 1e9);
            assert!(v.wrecked);
            assert_eq!(combat.wrecked_now, [(0, hers)]);
            assert_eq!(combat.take_remarks(), []);
        }
    }

    #[test]
    fn her_wrecked_vehicle_throws_her_clear_unhurt() {
        use m2_engine::tuning::VehicleTuning;
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let spec = crate::npc::tests::tank(VehicleTuning::default());
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        physics.step(dt);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.driving = Some(0);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        // Mattias's 120, as measured.
        let mut combat = Combat {
            hp: 120.0,
            ..Combat::default()
        };
        let full = combat.hp;
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        // Whole, she stays in it.
        combat.step(&mut field, Trigger::default(), dt);
        assert_eq!(field.player.driving, Some(0));
        assert_eq!(combat.hp, full);
        // Wrecked: the death exit, out at her seat, not hurt by it, her
        // ragdoll to start 10 m/s level away from the vehicle (no rig
        // here, so none is made: the launch stays as given).
        field.vehicles[0].wrecked = true;
        combat.step(&mut field, Trigger::default(), dt);
        assert_eq!(field.player.driving, None);
        assert_eq!(combat.hp, full, "no health lost at the wreck");
        let d = combat.death_exit.expect("a death exit");
        assert!((d.launch.with_y(0.0).length() - 7.071).abs() < 1e-3);
        assert!((d.launch.y - 7.071).abs() < 1e-3);
        assert!(d.launch.dot((d.out - d.vehicle).with_y(0.0)) >= 0.0);
        let middle = field
            .physics
            .vehicle_transform(id)
            .unwrap()
            .w_axis
            .truncate();
        let away = field
            .player
            .character
            .position
            .with_y(0.0)
            .distance(middle.with_y(0.0));
        assert!(away < 4.0, "{away} m from it");
    }

    /// A car left on its roof catches fire after 5 s and burns out, its
    /// driver in it to the end; a tank on its roof does not.
    #[test]
    fn a_car_on_its_roof_burns_out() {
        use m2_engine::tuning::VehicleTuning;
        let dt = 1.0 / 60.0;
        for tracked in [false, true] {
            let mut physics = ground();
            let spec = m2_engine::VehicleSpec {
                kind: if tracked { "tank" } else { "car" }.into(),
                tracked,
                mass: 1500.0,
                tuning: VehicleTuning {
                    health: Some(300.0),
                    burns_below: Some(20.0),
                    ..VehicleTuning::default()
                },
                ..crate::npc::tests::tank(VehicleTuning::default())
            };
            let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            physics.place_vehicle(
                id,
                Vec3::new(0.0, 2.1, 0.0),
                Quat::from_rotation_z(std::f32::consts::PI),
            );
            let mut vehicles = vec![ParkedVehicle {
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
            }];
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            player.driving = Some(0);
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut combat = Combat::default();
            let (mut alight, mut wrecked) = (None, None);
            for n in 0..60 * 30 {
                physics.step(dt);
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                combat.step(&mut field, Trigger::default(), dt);
                let t = n as f32 * dt;
                if vehicles[0].damage > 0.0 {
                    alight.get_or_insert(t);
                }
                if vehicles[0].wrecked {
                    wrecked.get_or_insert(t);
                } else {
                    assert_eq!(player.driving, Some(0), "in it until it goes");
                }
            }
            if tracked {
                assert_eq!((alight, wrecked), (None, None));
                continue;
            }
            let (alight, wrecked) = (alight.expect("alight"), wrecked.expect("burnt out"));
            assert!((5.0..7.0).contains(&alight), "alight at {alight}");
            // 19.5 of health, at the burn's 2 a second.
            assert!((wrecked - alight - 9.75).abs() < 0.1, "{alight} {wrecked}");
            assert_eq!(player.driving, None);
        }
    }

    /// A vehicle's gun of `template`, `clip` rounds in it; with
    /// `blast`, a launcher whose rounds burst (and are not counted).
    pub(crate) fn gun(template: u32, clip: u32, blast: bool) -> m2_engine::weapons::WeaponSpec {
        use m2_engine::weapons::{Ammo, WeaponSpec};
        WeaponSpec {
            template,
            name: format!("gun {template}"),
            model: None,
            class: None,
            clip_name: None,
            semi: false,
            rate_of_fire: 450.0,
            aim_ai: 15f32.to_radians(),
            clip,
            reserve_clips: 0,
            pellets: 1,
            rounds_per_reload: 0,
            scatter: 0.0,
            ammo: Ammo {
                template: template + 100,
                velocity: 400.0,
                max_velocity: 0.0,
                human_boost: 1.0,
                gravity: 0.0,
                damage: 10.0,
                damage_min: 10.0,
                falloff: (0.0, 0.0),
                dropoff: 0.0,
                hero: 1.0,
                key: None,
                blast: blast.then_some(m2_engine::weapons::Blast {
                    template: 1,
                    radius: 2.0,
                    damage: 40.0,
                    min_damage: 0.0,
                    max_force: 0.0,
                    key: None,
                    detail: 0,
                    arc: 0.0,
                    parts: None,
                }),
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
                noise: None,
            },
            lock_on: None,
            seeker: None,
            pickup: None,
            feel: Default::default(),
            hint: None,
            ui: None,
            assist: None,
            camera: None,
            scope: None,
        }
    }

    /// An army's vehicle fires only the guns somebody sits at: PmcCon002's
    /// patrol boats have a driver alone, and their empty side guns killed
    /// her three times (bot night of 2026-12-28).
    #[test]
    fn a_vehicles_gun_with_nobody_at_it_does_not_fire() {
        use m2_engine::weapons::Mounted;
        let dt = 1.0 / 60.0;
        // The health she loses in 3 s before a vehicle with a gunner's gun
        // and these in it, and how many of its guns have her for a foe:
        // then the same once more with `later` in it instead.
        let run = |crew: &[&str], later: &[&str]| {
            let seated = |seats: &[&str]| -> Vec<(String, String)> {
                let who = |s: &&str| (s.to_string(), "VZ Soldier".to_owned());
                seats.iter().map(who).collect()
            };
            let mut physics = ground();
            let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
            spec.kind = "car".into();
            spec.armed = vec![Mounted {
                seat: m2_assets::name_hash("seat_gunner"),
                priority: 0,
                weapon: gun(2, 500, false),
                nodes: Vec::new(),
            }];
            let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            physics.step(dt);
            let mut vehicles = vec![ParkedVehicle {
                spec,
                model: crate::npc::tests::empty_model(),
                id: Some(id),
                wrecked: false,
                guid: None,
                spot: None,
                crew: seated(crew),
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
            }];
            let mut player = Player::new(0.0, 20.0, 0.0, None);
            player.landed = true;
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut combat = Combat::default();
            let mut seen = Vec::new();
            for seats in [crew, later] {
                vehicles[0].crew = seated(seats);
                combat.hp = combat.max_hp;
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                let mut lost = 0.0;
                for _ in 0..180 {
                    let before = combat.hp;
                    combat.step(&mut field, Trigger::default(), dt);
                    lost += (before - combat.hp).max(0.0);
                }
                seen.push((lost > 0.0, combat.crews_on_her().len()));
            }
            seen
        };
        let (driver, both) = (["seat_driver"], ["seat_driver", "seat_gunner"]);
        assert_eq!(run(&both, &driver), [(true, 1), (false, 0)], "he leaves");
        assert_eq!(run(&driver, &both), [(false, 0), (true, 1)], "he comes");
        // A seat whose name isn't known is written as its hash.
        let hash = format!("{:08x}", m2_assets::name_hash("seat_gunner"));
        assert_eq!(run(&driver, &["seat_driver", &hash])[1], (true, 1));
    }

    // Seated at the wheel or at a vehicle's gun she fires it: only a
    // passenger of the scripts' helicopter has the trigger taken from her
    // (review of 2026-12-25: every vehicle's guns had stopped).
    #[test]
    fn seated_at_the_wheel_or_a_gun_she_fires_the_vehicles_weapons() {
        use m2_engine::weapons::Mounted;
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning::default());
        spec.kind = "car".into();
        let mounted = |seat: &str, weapon| Mounted {
            seat: m2_assets::name_hash(seat),
            priority: 0,
            weapon,
            nodes: Vec::new(),
        };
        spec.armed = vec![
            mounted("seat_driver", gun(1, 50, false)),
            mounted("seat_gunner", gun(2, 50, false)),
        ];
        spec.bomb_bay = Some(m2_engine::vehicle::BombBay {
            at: Vec3::ZERO,
            blast: None,
            gap: 1.0,
        });
        assert!(!spec.cannon(), "its driver's gun is a mounted one");
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        physics.step(dt);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        let mut people = People::default();
        let arsenal = Arsenal::default();
        // Rounds left in the driver's and the gunner's gun, and bombs let
        // go, after a frame of `pulled` in armed seat `seat`.
        let mut after = |seat: usize, pulled: Trigger| {
            let mut combat = Combat {
                seat,
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let t = crate::game::trigger_allowed(field.player, false, false, pulled);
            combat.step(&mut field, t, dt);
            let left = |g: usize| vehicles[0].rounds_of(&vehicles[0].spec.armed[g], 0);
            (left(0), left(1), combat.bombs_dropped)
        };
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        let throw = Trigger {
            throw: true,
            ..Trigger::default()
        };
        assert_eq!(after(0, fire), (Some(49), Some(50), 0), "driving");
        assert_eq!(after(1, fire), (Some(49), Some(49), 0), "at the gun");
        assert_eq!(after(0, throw), (Some(49), Some(49), 1), "the bomb bay");
    }

    #[test]
    fn the_gunner_seat_counts_its_guns_rounds_and_stops_when_dry() {
        use m2_engine::tuning::VehicleTuning;
        use m2_engine::weapons::Mounted;
        let gunner = m2_assets::name_hash("seat_gunner");
        let mounted = |seat, priority, weapon| Mounted {
            seat,
            priority,
            weapon,
            nodes: vec![Some(0)],
        };
        let driver = m2_assets::name_hash("seat_driver");
        let mut spec = crate::npc::tests::tank(VehicleTuning::default());
        // Its driver's seat mounts nothing; the gunner's a 3-round gun and
        // a 5-round launcher.
        spec.armed = vec![
            mounted(gunner, 0, gun(1, 3, false)),
            mounted(gunner, 1, gun(2, 5, true)),
        ];
        let mut v = ParkedVehicle {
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
        assert_eq!(armed_seats(&v), vec![driver, gunner]);
        let mg = v.spec.armed[0].clone();
        let launcher = v.spec.armed[1].clone();
        // The HUD counts her seat's gun of the switch's choice, else its
        // first; the driver's seat here has none.
        assert_eq!(
            v.seat_rounds(1, 0).map(|(w, n)| (w.template, n)),
            Some((1, 3))
        );
        assert_eq!(
            v.seat_rounds(1, 7).map(|(w, n)| (w.template, n)),
            Some((1, 3))
        );
        assert_eq!(v.seat_rounds(1, 1).map(|(_, n)| n), Some(5));
        assert_eq!(v.seat_rounds(0, 0), None);
        // The switch picks the second gun of a seat with two, and leaves a
        // seat with one on it; a tank's driver has both.
        assert_eq!(v.switched_gun(1, 1), 1);
        assert_eq!(v.switched_gun(0, 1), 1);
        let second = v.spec.armed.pop().unwrap();
        assert_eq!(v.switched_gun(1, 1), 0);
        assert_eq!(v.seat_rounds(1, 1).map(|(_, n)| n), Some(3));
        v.spec.armed.push(second);
        // Three shots take its three rounds; the fourth doesn't fire.
        assert!((0..3).all(|_| v.take_round(&mg, 0)));
        assert_eq!(v.seat_rounds(1, 0).map(|(_, n)| n), Some(0));
        assert!(!v.take_round(&mg, 0));
        // On a tank that gun is also the one the driver's switch fires
        // beside the cannon: one clip, whichever seat fires it.
        assert_eq!(v.machine_gun().map(|(w, n)| (w.template, n)), Some((1, 0)));
        assert_eq!(v.mg_fired, 3);
        // The launcher runs dry as the gun does.
        assert!((0..5).all(|_| v.take_round(&launcher, 0)));
        assert!(!v.take_round(&launcher, 0));
        assert_eq!(v.rounds_of(&launcher, 0), Some(0));
        // A second gun of the gunner's keeps its own count, and an
        // ammunition pickup fills it with the rest.
        v.spec.armed.push(mounted(gunner, 2, gun(3, 2, false)));
        let second = v.spec.armed[2].clone();
        assert!((0..2).all(|_| v.take_round(&second, 0)));
        assert!(!v.take_round(&second, 0));
        assert_eq!(v.mg_fired, 3);
        v.fired = 1;
        v.rearm();
        assert_eq!(v.fired, 0);
        assert_eq!(v.rounds_of(&mg, 0), Some(3));
        assert_eq!(v.rounds_of(&second, 0), Some(2));
        assert_eq!(v.rounds_of(&launcher, 0), Some(5));
        assert!(v.take_round(&second, 0));
        // The same weapon on hardpoints of its own is another object, with
        // a clip of its own.
        let mut other = second.clone();
        other.nodes = vec![Some(1)];
        assert_eq!(v.rounds_of(&second, 0), Some(1));
        assert_eq!(v.rounds_of(&other, 0), Some(2));
    }

    // A pull fires a pair of machine guns coupled to fire together, a round
    // out of each one's clip (0x82283A10), and the gun box adds the two up
    // (0x8234D030). In her hands and in a crew's.
    #[test]
    fn a_pair_of_guns_coupled_together_both_fire_at_a_pull() {
        let mut physics = ground();
        let mut heli = gunship(0.0);
        let [guns, pods] = [0, 1].map(|k| heli.spec.armed[k].clone());
        let mut left = guns.clone();
        let mut right = guns;
        (left.nodes, right.nodes) = (vec![Some(0)], vec![Some(1)]);
        let gap = left.weapon.gap();
        heli.spec.armed = vec![left, right, pods];
        heli.spec.rest = vec![Mat4::from_translation(Vec3::X); 2];
        heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0));
        let mut vehicles = vec![heli];
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let mut pull = |goal| {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.sounds.clear();
            let wait = combat.fire_mount(&mut field, 0, 0, 0, goal);
            let shots = (combat.sounds.iter())
                .filter(|s| matches!(s, Sound::Shot { .. }))
                .count();
            let v = &vehicles[0];
            let each = [0, 1].map(|k| v.rounds_of(&v.spec.armed[k], 0));
            (wait, shots, each, v.seat_rounds(0, 0).map(|r| r.1))
        };
        let (one, both) = (Some(299), Some(598));
        assert_eq!(pull(None), (Some(gap), 2, [one, one], both), "hers");
        // (A crew's clip is its own count, not hers.)
        let ahead = Some(Vec3::new(0.0, 60.0, 200.0));
        assert_eq!(pull(ahead), (Some(gap), 2, [one, one], both), "a crew's");
        assert_eq!(combat.mount_blooms.len(), 2, "a cone each");
    }

    // Two linked guns the model has no hardpoints for look the same, but
    // each has its own clip: a pull takes one round from each, and both run
    // dry after a clip's worth of pulls, not half of it. An endless reload
    // fills both and fires neither.
    #[test]
    fn linked_guns_without_hardpoints_each_keep_their_own_clip() {
        let mut physics = ground();
        let mut heli = gunship(0.0);
        let mut one = heli.spec.armed[0].clone();
        one.nodes = vec![None];
        one.weapon.clip = 3;
        heli.spec.armed = vec![one.clone(), one];
        heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0));
        let mut vehicles = vec![heli];
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let mut pull = |endless| {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.endless_ammo = endless;
            combat.sounds.clear();
            combat.fire_mount(&mut field, 0, 0, 0, None);
            let shots = (combat.sounds.iter())
                .filter(|s| matches!(s, Sound::Shot { .. }))
                .count();
            (shots, vehicles[0].seat_rounds(0, 0).map(|r| r.1))
        };
        let pulls = [false, false, false, false, true, true].map(&mut pull);
        let left = [(2, 4), (2, 2), (2, 0), (0, 0), (0, 6), (2, 4)];
        assert_eq!(pulls, left.map(|(shots, left)| (shots, Some(left))));
    }

    // A tank gunner's linked pair, the first of which the driver's switch
    // counts too: each still has its own clip, with places of their own or
    // without. No vehicle of the 360's records has such a pair.
    #[test]
    fn a_tank_gunners_linked_guns_each_keep_their_own_clip() {
        for places in [[Some(0), Some(1)], [None, None]] {
            let mut tank = gunship(0.0);
            let gunner = m2_assets::name_hash("seat_gunner");
            let mut one = tank.spec.armed[0].clone();
            (one.seat, one.weapon.clip) = (gunner, 3);
            tank.spec = crate::npc::tests::tank(Default::default());
            tank.spec.armed = places
                .map(|node| m2_engine::weapons::Mounted {
                    nodes: vec![node],
                    ..one.clone()
                })
                .to_vec();
            assert!(tank.spec.cannon());
            let left = |v: &ParkedVehicle| {
                let box_shows = v.seat_rounds(1, 0).map(|r| r.1);
                (v.machine_gun().map(|r| r.1), box_shows)
            };
            assert_eq!(left(&tank), (Some(3), Some(6)), "{places:?}");
            let guns: Vec<_> = (tank.coupled(gunner, 0).into_iter())
                .map(|(m, twin)| (m.clone(), twin))
                .collect();
            let mut pull = || guns.iter().filter(|(m, k)| tank.take_round(m, *k)).count();
            assert_eq!([(); 4].map(|()| pull()), [2, 2, 2, 0], "{places:?}");
            assert_eq!(left(&tank), (Some(0), Some(0)), "{places:?}");
            for (m, twin) in &guns {
                tank.reload_mount(m, *twin);
            }
            assert_eq!(left(&tank), (Some(3), Some(6)), "{places:?}");
        }
    }

    // The AI's riders fire coupled weapons at the chain's rate, as she
    // does (0x82283A10 is everyone's): an army's crew at her, and her own
    // gunner at a foe, with two pods of two rockets a second each, fire one
    // every quarter of a second.
    #[test]
    fn ai_crews_and_her_gunners_fire_pods_in_turn_at_the_chains_rate() {
        let dt = 1.0 / 60.0;
        for hers in [false, true] {
            let mut physics = ground();
            let mut car = gunship(0.0);
            car.spec.kind = "car".into();
            car.spec.muzzle = None;
            let mut pods = car.spec.armed[1].clone();
            pods.seat = m2_assets::name_hash("seat_gunner");
            pods.priority = 0;
            pods.weapon.rate_of_fire = 120.0;
            assert_eq!(pods.nodes.len(), 2);
            car.spec.armed = vec![pods];
            // Somebody at the gun, or it stays silent ([`manned`]).
            car.crew = vec![("seat_gunner".to_owned(), "VZ Soldier".to_owned())];
            car.id = Some(physics.add_vehicle(&car.spec, Vec3::Y * 0.1, 0.0));
            let mut vehicles = vec![car];
            // The target 20 m ahead of its nose: she, or a soldier.
            let mut player = Player::new(0.0, if hers { 0.0 } else { 20.0 }, 0.0, None);
            let mut people = People::default();
            if hers {
                player.driving = Some(0);
                people.rides(7);
                people.man_guns(7);
                let at = Vec3::new(0.0, 1.0, 20.0);
                let post = Brain::Post { facing: 0.0 };
                let mut foe = Npc::new(0, &rig(), at, 0.0, post, Some(1));
                foe.faction = Some("Vza");
                people.npcs.push(foe);
            } else {
                player.landed = true;
            }
            let arsenal = Arsenal::default();
            let mut combat = Combat::default();
            let mut shots = Vec::new();
            for tick in 0..100 {
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                if hers {
                    combat.gunners_fire(&mut field, dt);
                } else {
                    combat.crews_fire(&mut field, dt);
                }
                if !combat.projectiles.is_empty() {
                    shots.push(tick);
                    combat.projectiles.clear();
                }
            }
            assert!(shots.len() >= 5, "hers {hers}: {shots:?}");
            for pair in shots.windows(2) {
                let wait = pair[1] - pair[0];
                assert!((15..=16).contains(&wait), "hers {hers}: {shots:?}");
            }
        }
    }

    /// Rockets her two pods of 8 (one a second each) launch in 20 s of holding
    /// the trigger, stepped at 1/30 s, and how many are then left.
    fn rockets_launched(
        vehicles: &mut [ParkedVehicle],
        physics: &mut Physics,
        endless_ammo: bool,
    ) -> (u32, Option<u32>) {
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        player.driving = Some(0);
        player.seated = true;
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat {
            vehicle_gun: 1,
            endless_ammo,
            ..Combat::default()
        };
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        for _ in 0..600 {
            let mut field = Field {
                physics: &mut *physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut *vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, fire, 1.0 / 30.0);
            // Out of the way before they burst.
            combat.projectiles.clear();
        }
        let left = vehicles[0].seat_rounds(0, 1).map(|(_, n)| n);
        (combat.mount_launches, left)
    }

    // Each pod is a weapon with a clip of its own and no spare
    // (0x823F8D90); a shot takes a round and an empty one fires nothing
    // (0x82283A10, 0x822836A8), until the vehicle takes ammunition, which
    // fills every pod (0x82290430, 0x82285AF8).
    #[test]
    fn a_helicopters_pods_hold_a_clip_each_and_stay_empty_until_rearmed() {
        let mut physics = ground();
        let mut heli = gunship(0.0);
        heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0));
        let mut vehicles = [heli];
        assert_eq!(vehicles[0].seat_rounds(0, 1).map(|(_, n)| n), Some(16));
        let fired = rockets_launched(&mut vehicles, &mut physics, false);
        assert_eq!(fired, (16, Some(0)));
        let fired = rockets_launched(&mut vehicles, &mut physics, false);
        assert_eq!(fired, (0, Some(0)), "no reload of its own");
        vehicles[0].rearm();
        let fired = rockets_launched(&mut vehicles, &mut physics, false);
        assert_eq!(fired, (16, Some(0)));
    }

    // With endless ammunition the pull on an empty launcher reloads every
    // pod at once (0x8227F600, 0x822853F8): the rate never breaks.
    #[test]
    fn endless_ammunition_reloads_a_vehicles_launcher_at_the_next_pull() {
        let mut physics = ground();
        let mut heli = gunship(0.0);
        heli.id = Some(physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0));
        let mut vehicles = [heli];
        let (fired, left) = rockets_launched(&mut vehicles, &mut physics, true);
        assert!(
            (38..=40).contains(&fired),
            "{fired} in 20 s from two pods of one a second each (0x823FA280)"
        );
        assert_eq!(left, Some(48 - fired));
    }

    /// An attack helicopter as her play had one (2026-12-24): a turret
    /// with a gun on it, and in the driver's seat a machine gun, then two
    /// rocket pods, the slowest weapon it mounts. Its rockets fall by
    /// `gravity` and are drawn as model 77.
    pub(crate) fn gunship(gravity: f32) -> ParkedVehicle {
        use m2_engine::tuning::{GunTuning, VehicleTuning};
        use m2_engine::weapons::{GunUi, Mounted};
        let ui = |icon| {
            Some(GunUi {
                icon,
                reticle: icon + 1,
                crosshair: true,
                reticle_type: 0,
                health_type: 0,
            })
        };
        let mut pods = gun(2, 8, true);
        pods.rate_of_fire = 60.0;
        pods.ui = ui(0x20);
        pods.ammo.velocity = 60.0;
        pods.ammo.gravity = gravity;
        pods.ammo.model = Some(77);
        let mut mg = gun(1, 300, false);
        mg.ui = ui(0x10);
        let mut spec = crate::npc::tests::tank(VehicleTuning {
            gun: Some(GunTuning {
                weapon: 2,
                rate_of_fire: 60.0,
                rounds: 8,
                velocity: 60.0,
                max_velocity: 60.0,
                gravity_scale: gravity,
                flash: None,
                sound_bank: None,
            }),
            ..VehicleTuning::default()
        });
        spec.kind = m2_engine::vehicle::HELICOPTER.into();
        spec.tracked = false;
        spec.armed = [mg, pods]
            .into_iter()
            .enumerate()
            .map(|(priority, weapon)| Mounted {
                seat: m2_assets::name_hash("seat_driver"),
                priority,
                nodes: vec![None; weapon.template as usize],
                weapon,
            })
            .collect();
        ParkedVehicle {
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

    /// A round's record as the 360's `ProjectilePhysics` gives it:
    /// `Damage`, `DamageDropoff`, its start, its stop, `DamageMinimum` and
    /// `HeroMultiplier`. It bursts, for no damage.
    fn shell_of([damage, dropoff, start, stop, least, hero]: [f32; 6]) -> Ammo {
        let mut ammo = gun(1, 1, true).ammo;
        ammo.damage = damage;
        ammo.dropoff = dropoff;
        ammo.falloff = (start, stop);
        ammo.damage_min = least;
        ammo.hero = hero;
        ammo.key = Some(m2_assets::name_hash("RocketLarge"));
        ammo.blast = ammo.blast.map(|b| Blast { damage: 0.0, ..b });
        ammo
    }

    /// `Tank Shell (Default)` (0x80005696), 0x80009b30 and the RPG's
    /// rocket (0x80004373), from the 360's data.
    const TANK_SHELL: [f32; 6] = [100.0, 1.0, 25.0, 300.0, 50.0, 1.5];
    const SHELL_9B30: [f32; 6] = [85.0, 1.0, 25.0, 300.0, 50.0, 2.0];
    const RPG_ROCKET: [f32; 6] = [100.0, 0.0, 0.0, 300.0, 10.0, 1.5];

    /// Who fires a round, each through the game's own way to fire it.
    #[derive(Clone, Copy, Debug)]
    enum Firer {
        HerCannon,
        HerMount,
        HerLauncher,
        CrewsMount,
        Soldier,
        /// A round fired by no one ([`Combat::fire_round`]).
        NoOne,
        /// Her rifle: a bullet, no shell or rocket.
        HerRifle,
    }

    /// What a wall `off` metres on takes itself of `ammo` fired by `by`,
    /// before the damage table's cell.
    fn a_wall_takes(by: Firer, ammo: Ammo, off: f32) -> f32 {
        use m2_engine::tuning::{GunTuning, VehicleTuning};
        let mut physics = ground();
        let wall = m2_engine::physics::CollisionShape::cuboid(Vec3::new(5.0, 5.0, 0.5));
        let key = StaticKey::Entity(9);
        physics.add_static(key, &wall, Vec3::new(0.0, 50.0, off + 0.5), Quat::IDENTITY);
        let mut tank = crate::scene::tests::parked(None, None);
        tank.spec = crate::npc::tests::tank(VehicleTuning {
            gun: Some(GunTuning {
                weapon: 5,
                rate_of_fire: 45.0,
                rounds: 9,
                velocity: 72.0,
                max_velocity: 72.0,
                gravity_scale: 0.0,
                flash: None,
                sound_bank: None,
            }),
            ..VehicleTuning::default()
        });
        let mut heli = gunship(0.0);
        heli.spec.armed[1].weapon.ammo = ammo;
        let mut vehicles = vec![tank, heli];
        for (v, x) in vehicles.iter_mut().zip([60.0, 90.0]) {
            v.id = Some(physics.add_vehicle(&v.spec, Vec3::new(x, 0.1, 0.0), 0.0));
        }
        physics.step(1.0 / 60.0);
        let mut player = Player::new(-60.0, 0.0, 0.0, None);
        let mut people = People::default();
        let post = Brain::Post { facing: 0.0 };
        let at = Vec3::new(-90.0, 0.0, 0.0);
        people
            .npcs
            .push(Npc::new(0, &rig(), at, 0.0, post, Some(1)));
        people.npcs[0].launcher = Some(m2_engine::weapons::NpcLauncher {
            ammo,
            ..crate::npc::tests::soldier_launcher()
        });
        let mut combat = Combat {
            launcher: Rifle {
                ammo: Some(ammo),
                ..Rifle::launcher(Weapon::Rpg)
            },
            launcher_rounds: Some(Rounds { clip: 1, stored: 0 }),
            ..Combat::default()
        };
        combat.shells.insert(5, ammo);
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &Arsenal::default(),
            explosives: &mut [],
        };
        let f = &mut field;
        let ahead = Some(Vec3::new(90.0, 2.0, 100.0));
        match by {
            Firer::HerCannon => combat.vehicle_fire(f, 0, false),
            Firer::HerMount => drop(combat.fire_mount(f, 1, 0, 1, None)),
            Firer::HerLauncher => combat.launch(f),
            Firer::CrewsMount => drop(combat.fire_mount(f, 1, 0, 1, ahead)),
            Firer::Soldier => combat.npc_launch(f, 0, ahead, None),
            Firer::NoOne => combat.fire_round(Vec3::ZERO, Vec3::Z, &ammo),
            Firer::HerRifle => combat.projectiles.push(Projectile::Bullet {
                at: Vec3::ZERO,
                velocity: Vec3::Z,
                flown: 0.0,
                shot: Shot {
                    ammo: Some(ammo),
                    damage: 0.0,
                    firing: 0,
                    round: Round::Bullet,
                },
            }),
        }
        // The round as it was launched, but flying at the wall.
        assert_eq!(combat.projectiles.len(), 1, "{by:?}");
        let (Projectile::Rocket { at, velocity, .. } | Projectile::Bullet { at, velocity, .. }) =
            &mut combat.projectiles[0]
        else {
            panic!("{by:?} fires no rocket, shell or bullet");
        };
        (*at, *velocity) = (Vec3::Y * 50.0, Vec3::Z * 144.0);
        for _ in 0..120 {
            combat.fly(f, 1.0 / 60.0);
        }
        let hit = combat.struck.iter().find(|s| s.key == Some(key));
        hit.expect("the wall is struck").round
    }

    // 0x82296940: a shell's own damage falls by its `DamageDropoff` a metre
    // past `DamageDropoffStart`, never under `DamageMinimum`, whoever fires
    // it, and with a blast or without.
    #[test]
    fn a_shells_own_damage_falls_with_the_metres_it_flew() {
        let shell = shell_of(TANK_SHELL);
        let inert = Ammo {
            blast: None,
            ..shell
        };
        for (off, damage) in [(10.0, 100.0), (45.0, 80.0), (90.0, 50.0)] {
            for (by, ammo) in [
                (Firer::NoOne, shell),
                (Firer::NoOne, inert),
                (Firer::CrewsMount, shell),
                (Firer::Soldier, shell),
            ] {
                let took = a_wall_takes(by, ammo, off);
                assert!((took - damage).abs() < 0.1, "{by:?} at {off} m: {took}");
            }
        }
    }

    // 0x82296940: her shells and rockets do their `HeroMultiplier` times
    // that, from every gun she holds; no one else's do.
    #[test]
    fn her_shells_and_rockets_do_their_hero_multiple() {
        let shell = shell_of(TANK_SHELL);
        for by in [Firer::HerCannon, Firer::HerMount, Firer::HerLauncher] {
            let took = a_wall_takes(by, shell, 10.0);
            assert!((took - 150.0).abs() < 0.1, "{by:?}: {took}");
        }
        for by in [Firer::CrewsMount, Firer::Soldier, Firer::NoOne] {
            let took = a_wall_takes(by, shell, 10.0);
            assert!((took - 100.0).abs() < 0.1, "{by:?}: {took}");
        }
        // The multiple is of what is left after the drop.
        let took = a_wall_takes(Firer::HerCannon, shell, 90.0);
        assert!((took - 75.0).abs() < 0.1, "{took}");
        // The shell of 85 does 100 from 60 m on and 170 from close.
        let other = shell_of(SHELL_9B30);
        let took = [10.0, 90.0].map(|off| a_wall_takes(Firer::HerCannon, other, off));
        assert!((took[0] - 170.0).abs() < 0.1 && (took[1] - 100.0).abs() < 0.1);
        // The RPG's rocket has the multiple and no drop.
        for off in [10.0, 90.0] {
            let took = a_wall_takes(Firer::HerLauncher, shell_of(RPG_ROCKET), off);
            assert!((took - 150.0).abs() < 0.1, "{off} m: {took}");
        }
    }

    // What neither rule covers does what it did before them: a rocket whose
    // record has no drop, fired by a soldier or with a `HeroMultiplier` of
    // 1, and her carbine's bullet (0x8000af92) on a wall, which is no shell
    // or rocket.
    #[test]
    fn rounds_neither_rule_covers_do_the_damage_they_did() {
        let rocket = shell_of(RPG_ROCKET);
        let plain = Ammo {
            hero: 1.0,
            ..rocket
        };
        for off in [10.0, 90.0] {
            assert_eq!(a_wall_takes(Firer::Soldier, rocket, off), 100.0);
            for by in [Firer::HerLauncher, Firer::HerCannon, Firer::HerMount] {
                assert_eq!(a_wall_takes(by, plain, off), 100.0, "{by:?}");
            }
        }
        let bullet = shell_of([6.0, 0.1, 15.0, 50.0, 3.0, 3.0]);
        for (off, damage) in [(10.0, 6.0), (30.0, 4.5), (90.0, 3.0)] {
            let took = a_wall_takes(Firer::HerRifle, bullet, off);
            assert!((took - damage).abs() < 0.01, "{off} m: {took}");
        }
    }

    // #1747: her helicopter's rockets went as a tank's shells: along the
    // turret, with no trail, and (a shell with no model) unseen. They leave
    // as the seat's mount: for the crosshair however far off the nose
    // (0x82298208), as their own template's model with its trail.
    #[test]
    fn a_helicopters_rockets_are_seen_and_make_for_the_crosshair() {
        for gravity in [0.0, 1.0] {
            let dt = 1.0 / 60.0;
            let mut physics = ground();
            let mut heli = gunship(gravity);
            assert!(!heli.spec.cannon(), "its pods are no tank's cannon");
            let id = physics.add_vehicle(&heli.spec, Vec3::Y * 60.0, 0.0);
            heli.id = Some(id);
            let mut vehicles = vec![heli];
            // She looks 40 degrees to the side of its nose, a little down.
            let mut player = Player::new(0.0, 60.0, 0.0, None);
            player.character.position = Vec3::Y * 60.0;
            player.driving = Some(0);
            player.seated = true;
            player.yaw = 40f32.to_radians();
            player.pitch = -0.3;
            let mut people = People::default();
            let mut arsenal = Arsenal::default();
            let model = || crate::npc::tests::empty_model();
            arsenal.add_model(77, model(), (Vec3::Z, None), None);
            arsenal.add("rocket", model(), (Vec3::Z, None), None);
            let mut combat = Combat {
                vehicle_gun: 1,
                ..Combat::default()
            };
            let fire = Trigger {
                fire: true,
                ..Trigger::default()
            };
            let mut trails = std::collections::HashSet::new();
            let mut first = None;
            // Long enough for three rockets: each pod's fires once a second,
            // and the two take turns (0x823FA280).
            for _ in 0..70 {
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                let goal = Combat::aim_point(field.physics, field.people, field.player, Some(id));
                combat.step(&mut field, fire, dt);
                first = first.or_else(|| {
                    let (what, at, velocity) = combat.projectiles().next()?;
                    Some((what, at, velocity, goal))
                });
                for fx in combat.game_fx.drain(..) {
                    if fx.template == FxTemplate::Id(102) {
                        assert!(fx.turn.is_some());
                        trails.insert(fx.hold.expect("held as it flies"));
                    }
                }
            }
            let (what, at, velocity, goal) = first.expect("a rocket in flight");
            let own = if gravity > 0.0 {
                Flying::Round(Some(77))
            } else {
                Flying::Rocket(Some(77))
            };
            assert_eq!(what, own);
            let drawn = arsenal.flying(what).expect("drawn");
            assert!(std::ptr::eq(drawn, &arsenal.by_model[&77]));
            // One whose model is not loaded has the RPG's stand in.
            assert!(arsenal.flying(Flying::Rocket(Some(5))).is_some());
            // For the crosshair, not down the nose (a lobbed one across).
            let flat = |v: Vec3| v.with_y(0.0).normalize();
            assert!(flat(velocity).angle_between(flat(goal - at)) < 0.02);
            assert!(flat(velocity).angle_between(Vec3::Z) > 0.5);
            if gravity == 0.0 {
                assert!(velocity.angle_between(goal - at) < 0.02);
            }
            // Each has a trail of its own.
            assert_eq!(trails.len(), 3, "{trails:?}");
        }
    }

    #[test]
    fn a_tank_fires_no_more_shells_than_its_cannon_carries() {
        use m2_engine::tuning::{GunTuning, RoundScale, VehicleTuning};
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        // Its cannon carries two shells and could fire ten a second.
        let gun = GunTuning {
            weapon: 1,
            rate_of_fire: 600.0,
            rounds: 2,
            velocity: 72.0,
            max_velocity: 72.0,
            gravity_scale: 1.0,
            flash: None,
            sound_bank: None,
        };
        let spec = crate::npc::tests::tank(VehicleTuning {
            gun: Some(gun),
            ..VehicleTuning::default()
        });
        // Facing a quarter round from the world's +Z.
        let yaw = std::f32::consts::FRAC_PI_2;
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), yaw);
        physics.step(dt);
        let mut vehicles = vec![ParkedVehicle {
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
        }];
        assert_eq!(vehicles[0].rounds(), Some(2));
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.driving = Some(0);
        // Drawn at the controls (`Hijacks::update`), as she is in play.
        player.seated = true;
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        // Its gun's template (`Mounted Tank Gun (Default)`) has a sound set:
        // its shots carry it, to be heard as that set's shot.
        combat.feels.insert(
            gun.weapon,
            Feel {
                sound_set: Some(0x40b7_1f4e),
                flash: Some(0x8000_8021),
                ..Feel::default()
            },
        );
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        let mut flashes = Vec::new();
        // Two seconds of holding the trigger: two shells, then none.
        let mut shots = 0;
        for _ in 0..120 {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let fire = crate::game::trigger_allowed(field.player, false, false, fire);
            combat.step(&mut field, fire, dt);
            flashes.append(&mut combat.game_fx);
            let sounds = combat.take_sounds();
            shots += sounds
                .iter()
                .filter(|s| {
                    matches!(
                        s,
                        Sound::Cannon {
                            set: Some(0x40b7_1f4e),
                            ..
                        }
                    )
                })
                .count();
        }
        assert_eq!(shots, 2);
        // Each with its own gun's muzzle flash, blowing along the barrel
        // (#1541: it showed the recoilless rifle's, turned as the world is).
        flashes.retain(|fx| fx.template == FxTemplate::Id(0x8000_8021));
        assert_eq!(flashes.len(), 2);
        let body = physics.vehicle_transform(id).expect("the tank");
        let barrel = body.transform_vector3(Vec3::Z);
        for fx in &flashes {
            let way = fx.turn.expect("turned") * Vec3::Z;
            assert!(way.angle_between(barrel) < 0.1, "{way} {barrel}");
        }
        assert_eq!(vehicles[0].rounds(), Some(0));
        // A tank's template: heavy armour, thrown a fifth as far by blasts
        // (no damage table here, so a blast does all its damage: five
        // times a tank's 125 health keeps the hit in range).
        let t = &mut vehicles[0].spec.tuning;
        (t.health, t.armour, t.blast_scale, t.burns_below) =
            (Some(625.0), Some(4), Some(0.2), Some(150.0));
        // The damage table's `Tank` row: rounds do nothing.
        t.rounds = Some(RoundScale::default());
        assert_eq!(vehicles[0].health(), 100.0);
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        // A rifle round does nothing to it; a blast beside it some.
        let side = (Vec3::new(5.0, 1.0, 0.0), Vec3::NEG_X, 4.0);
        combat.round_on_vehicle(&mut field, side, (6.0, Round::Bullet), None);
        assert_eq!(field.vehicles[0].damage, 0.0);
        combat.explode_keyed(
            &mut field,
            Vec3::new(2.0, 1.0, 0.0),
            Some(test_blast()),
            test_blast().key,
        );
        let hit = field.vehicles[0].health();
        assert!((60.0..90.0).contains(&hit), "{hit}");
        assert!(!field.vehicles[0].wrecked);
        // A `Car`, the carbine tells, a fortieth of a round at a time;
        // burning, it goes in the end.
        field.vehicles[0].spec.tuning.rounds = Some(RoundScale {
            bullet: 0.025,
            bullet_large: 0.1,
        });
        let before = field.vehicles[0].damage;
        combat.round_on_vehicle(&mut field, side, (6.0, Round::Bullet), None);
        assert!((field.vehicles[0].damage - before - 0.15).abs() < 1e-4);
        assert!(field.vehicles[0].health() < hit);
        field.vehicles[0].damage = 600.0;
        for _ in 0..60 * 15 {
            combat.burn_vehicles(&mut field, dt);
        }
        assert!(field.vehicles[0].wrecked);
        assert_eq!(field.vehicles[0].health(), 0.0);
        // A car's gun (none here) doesn't count.
        vehicles[0].spec.kind = "car".into();
        vehicles[0].spec.tuning.gun = None;
        assert_eq!(vehicles[0].rounds(), None);
    }

    /// An air strike's frag falls off as the 360 falls a blast off
    /// (0x82291640): near its edge she takes its template's `MinDamage`,
    /// not the little the falloff leaves.
    // The 360 measures area damage to the body's box (0x82291640 ->
    // 0x82291578): a hand grenade (160 over 5 m) 1 m off an ambulance's
    // flank, 2.1 m from its middle, does 128 before its cell, not the 144
    // the old middle-less-a-quarter distance gave (ChiCon009, #1333: with
    // `Car`'s 0.5 of an `Explosion`, 64 against 72).
    #[test]
    fn a_blast_is_measured_to_the_vehicles_box() {
        let bounds = (Vec3::new(-1.1, 0.0, -3.2), Vec3::new(1.1, 2.6, 3.2));
        let turned = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(10.0, 0.0, 5.0),
        );
        // Beside its flank, in its own frame (2.1, 0.3, 0).
        let at = turned.transform_point3(Vec3::new(2.1, 0.3, 0.0));
        let d = box_distance(turned, bounds, at);
        assert!((d - 1.0).abs() < 1e-4, "{d}");
        let damage = m2_engine::durability::blast_damage(160.0, 0.0, 5.0, d);
        assert!((damage - 128.0).abs() < 1e-2, "{damage}");
        // Off its nose the same 2.1 m from its middle: 1 m short of it,
        // inside its length, so none at all from the box.
        let inside = turned.transform_point3(Vec3::new(0.0, 0.3, 2.1));
        assert_eq!(box_distance(turned, bounds, inside), 0.0);
        // Past a corner: both ways out.
        let corner = turned.transform_point3(Vec3::new(4.1, 1.0, 7.2));
        assert!((box_distance(turned, bounds, corner) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn a_blast_near_its_edge_does_its_least() {
        let taken = |least: f32| {
            let mut physics = Physics::new();
            let mut player = Player::new(9.0, 0.0, 0.0, None);
            player.landed = true;
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            let mut combat = Combat::default();
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.harm_at(
                &mut field,
                Vec3::new(0.0, 1.0, 0.0),
                10.0,
                100.0,
                least,
                (0, None, None),
            );
            combat.tally.taken_blasts
        };
        let none = taken(0.0);
        let least = taken(30.0);
        assert!(none > 0.0);
        // 9 m of 10: a tenth of 100 against the least 30.
        assert!((least / none - 3.0).abs() < 0.05, "{none} vs {least}");
    }

    /// Seated, a blast finds her only in a `bIsRiderVulnerable` seat,
    /// whose rider's body stays in the physics world (0x82291B88's box
    /// search, 0x822A0958): at the seat, not in a closed one.
    #[test]
    fn a_blast_finds_her_seated_only_in_an_exposed_seat() {
        let taken = |exposed: Option<Vec3>| {
            let mut physics = Physics::new();
            let mut player = Player::new(50.0, 0.0, 50.0, None);
            player.landed = true;
            player.driving = Some(0);
            player.seat_exposed = exposed;
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            // An exposed seat is a `bIsPlayerVulnerable` one too.
            let mut combat = Combat {
                her_seat_vulnerable: exposed.is_some(),
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.harm_at(
                &mut field,
                Vec3::new(0.0, 1.0, 0.0),
                10.0,
                100.0,
                0.0,
                (0, None, None),
            );
            combat.tally.taken_blasts
        };
        assert_eq!(taken(None), 0.0);
        assert!(taken(Some(Vec3::new(3.0, 1.0, 0.0))) > 0.0);
        // The seat's place, not her stored one, is what the blast reaches.
        assert_eq!(taken(Some(Vec3::new(30.0, 1.0, 0.0))), 0.0);
    }

    /// An air strike's blast with its template's `Detail`: a wall stops
    /// a one-ray blast, and she is found in its search box's corner,
    /// past the reach, taking its least (0x82291B88, 0x82291640).
    #[test]
    fn an_air_strikes_blast_has_cover_and_box_corners() {
        let taken = |at: Vec3, wall: bool, least: f32| {
            let mut physics = crate::npc::tests::ground();
            if wall {
                physics.add_static(
                    StaticKey::Entity(77),
                    &m2_engine::CollisionShape::cuboid(Vec3::new(0.2, 3.0, 3.0)),
                    Vec3::new(1.5, 0.0, 0.0),
                    Quat::IDENTITY,
                );
                physics.step(1.0 / 60.0);
            }
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            for _ in 0..usize::from(crate::player::SETTLED) {
                player.update(&physics, crate::player::Intent::default(), 1.0 / 60.0);
            }
            let mut people = People::default();
            let arsenal = Arsenal::default();
            let mut vehicles: Vec<ParkedVehicle> = Vec::new();
            let mut combat = Combat::default();
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            let at = field.player.character.position + at;
            combat.harm_at(&mut field, at, 10.0, 100.0, least, (0, None, Some(1)));
            combat.tally.taken_blasts
        };
        let near = Vec3::new(3.0, 1.0, 0.0);
        assert!(taken(near, false, 0.0) > 0.0);
        assert_eq!(taken(near, true, 0.0), 0.0);
        // 9 m across and 9 m along: 12.7 m off, in the 10 m box's corner.
        let corner = Vec3::new(9.0, 1.0, 9.0);
        assert!(taken(corner, false, 30.0) > 0.0);
        assert_eq!(taken(corner, false, 0.0), 0.0);
    }

    /// A round with no blast (a chain cannon's: no `Explosive` reached
    /// from it) hurts the one it strikes by its own `Damage`, and nobody
    /// else: a bystander 2 m off and she, 2 m off, are not hurt or pushed.
    #[test]
    fn a_round_with_no_blast_hurts_only_what_it_strikes() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(2.0, 0.0, 12.0, None);
        let mut people = People::default();
        for (x, z) in [(0.0, 12.0), (-2.0, 12.0)] {
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(x, 1.0, z),
                std::f32::consts::PI,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
        }
        for _ in 0..3 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            player.update(&physics, Default::default(), dt);
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let ammo = m2_engine::weapons::Ammo {
            template: 1,
            velocity: 300.0,
            max_velocity: 0.0,
            human_boost: 1.0,
            gravity: 0.0,
            noise: None,
            damage: 30.0,
            damage_min: 0.0,
            falloff: (0.0, 0.0),
            dropoff: 1.0,
            hero: 1.0,
            key: Some(m2_assets::name_hash("BulletLarge")),
            blast: None,
            timer: None,
            timer_blast: None,
            homing: None,
            model: None,
            sticky: false,
        };
        assert!(ammo.burst().is_none());
        let before: Vec<(f32, Vec3)> = people
            .npcs
            .iter()
            .map(|n| (n.hp, n.character.velocity))
            .collect();
        let (hp, her_v) = (combat.hp, player.character.velocity);
        let chest = people.npcs[0].chest();
        combat.fire_round(chest - Vec3::Z * 10.0, chest, &ammo);
        for _ in 0..10 {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, Trigger::default(), dt);
        }
        assert!(people.npcs[0].hp < before[0].0, "the one struck is hurt");
        assert_eq!(people.npcs[1].hp, before[1].0, "the bystander is not hurt");
        assert_eq!(people.npcs[1].character.velocity, before[1].1, "nor pushed");
        assert_eq!(combat.hp, hp, "she is not hurt");
        assert_eq!(player.character.velocity, her_v, "nor pushed");
    }

    /// Her rifle's round flies (no hitscan, 0x82297230): at 340 m/s a
    /// soldier 30 m off is struck on its sixth 1/60 s step, not before, and
    /// takes its damage over the 30 m it flew (0x82296940): 4.5 of the
    /// carbine round's 6, as 10 m off it takes all 6.
    #[test]
    fn her_rifle_round_flies_and_falls_off_with_the_metres_it_flew() {
        let dt = 1.0 / 60.0;
        let carbine = m2_engine::weapons::Ammo {
            template: 1,
            velocity: 42.5,
            max_velocity: 300.0,
            human_boost: 8.0,
            gravity: 0.0,
            noise: None,
            damage: 6.0,
            damage_min: 3.0,
            falloff: (15.0, 50.0),
            dropoff: 0.1,
            hero: 1.0,
            key: None,
            blast: None,
            timer: None,
            timer_blast: None,
            homing: None,
            model: None,
            sticky: false,
        };
        let lost = |off: f32| -> (Vec<f32>, f32) {
            let mut physics = ground();
            let mut player = Player::new(0.0, 0.0, -50.0, None);
            let mut people = People::default();
            people.npcs.push(Npc::new(
                0,
                &rig(),
                Vec3::new(0.0, 1.0, off),
                std::f32::consts::PI,
                Brain::Post { facing: 0.0 },
                Some(1),
            ));
            for _ in 0..3 {
                people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            }
            let arsenal = Arsenal::default();
            let mut vehicles = Vec::new();
            let mut combat = Combat::default();
            let hp = people.npcs[0].hp;
            let from = people.npcs[0].chest() - Vec3::Z * off;
            combat.projectiles.push(Projectile::Bullet {
                at: from,
                velocity: Vec3::Z * carbine.human_speed(),
                flown: 0.0,
                shot: Shot {
                    ammo: Some(carbine),
                    damage: 0.0,
                    firing: 0,
                    round: Round::Bullet,
                },
            });
            let mut after = Vec::new();
            for _ in 0..8 {
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                combat.fly(&mut field, dt);
                after.push(hp - people.npcs[0].hp);
            }
            let last = *after.last().unwrap();
            (after, last)
        };
        let (steps, far) = lost(30.0);
        let first = steps.iter().position(|&l| l > 0.0);
        assert_eq!(first, Some(5), "{steps:?}");
        let (_, near) = lost(10.0);
        assert!(near > 0.0 && far > 0.0);
        assert!((far / near - 0.75).abs() < 0.02, "{far} {near}");
    }

    /// Her limp body lasts while she is down and goes when she is up
    /// again, whatever put her back on her feet.
    #[test]
    fn her_limp_body_goes_when_she_is_up_again() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut combat = Combat::default();
        let doll = physics.add_ragdoll(&[None], &[Mat4::IDENTITY], Vec3::ZERO);
        player.ragdoll = Some(doll);
        player.down = true;
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        combat.step(&mut field, Trigger::default(), 1.0 / 60.0);
        assert_eq!(field.player.ragdoll, Some(doll), "kept while she is down");
        assert!(field.physics.ragdoll_nodes(doll).is_some());
        field.player.down = false;
        combat.step(&mut field, Trigger::default(), 1.0 / 60.0);
        assert_eq!(field.player.ragdoll, None);
        assert!(field.physics.ragdoll_nodes(doll).is_none());
    }

    /// With the scripts running a death goes to them: she stays down past
    /// the alpha's 2.5 s, and gets up at once with their health when their
    /// revive comes, with no `Hero.OnDeath` of ours.
    #[test]
    fn a_scripted_death_waits_for_the_scripts_revive() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut combat = Combat {
            scripted_health: true,
            ..Combat::default()
        };
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        // Left under 0.01 health she is dead, as the 360's health change
        // has it (0x822889F8), not only at nothing.
        combat.hurt_player(&mut field, combat.hp - 0.005, None);
        assert!(field.player.down && combat.died, "{} left", combat.hp);
        let dt = 1.0 / 60.0;
        for _ in 0..60 * 5 {
            combat.step(&mut field, Trigger::default(), dt);
        }
        assert!(field.player.down, "still down 5 s on");
        // The fail fanfare waiting for her answer holds the fallback off,
        // however long she takes.
        combat.fanfare_waiting = true;
        for _ in 0..(60.0 * crate::death::SCRIPTS_WAIT * 2.0) as usize {
            combat.step(&mut field, Trigger::default(), dt);
        }
        assert!(field.player.down && !combat.revived);
        combat.fanfare_waiting = false;
        combat.revive_hp = Some(100.0);
        combat.step(&mut field, Trigger::default(), dt);
        assert!(!field.player.down);
        assert_eq!(combat.hp, 100.0);
        assert!(!combat.revived, "their revive: no Hero.OnDeath of ours");
        // Without the scripts: up after 2.5 s at full health, as before.
        let mut alone = Combat::default();
        alone.hurt_player(&mut field, 1.0e6, None);
        assert!(!alone.died);
        for _ in 0..(60.0 * 2.6) as usize {
            alone.step(&mut field, Trigger::default(), dt);
        }
        assert!(!field.player.down && alone.revived);
    }

    /// Killed on foot with no body loaded there is nothing to go limp;
    /// she is down all the same.
    #[test]
    fn a_death_without_a_body_is_still_a_death() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        combat.hurt_player(&mut field, 1.0e6, None);
        assert!(field.player.down);
        assert_eq!(field.player.ragdoll, None);
    }

    /// A limp body under a falling block: what [`Combat::limp_crushes`]
    /// does to her (`her`) or a person, with the block as a crusher of
    /// `modifier` (none: plain debris). Returns (hits, her or the person's
    /// health after, her survival).
    /// (hits as [`Combat::limp_crushes`] gives them, health, survival)
    type Crushed = (Vec<(Option<usize>, f32, bool)>, f32, bool);

    fn crushed_limp(her: bool, modifier: Option<f32>) -> Crushed {
        crushed_limp_by(her, modifier, false)
    }

    /// As [`crushed_limp`], the piece's modifier given up front
    /// (`debris_crushers`) or, `looked_up`, only by the lookup
    /// `limp_crushes` is handed (a broken-apart or knocked-loose piece).
    fn crushed_limp_by(her: bool, modifier: Option<f32>, looked_up: bool) -> Crushed {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let nodes = [
            Mat4::from_translation(Vec3::new(0.0, 0.2, 0.0)),
            Mat4::from_translation(Vec3::new(0.5, 0.2, 0.0)),
            Mat4::from_translation(Vec3::new(1.0, 0.2, 0.0)),
        ];
        let doll = physics.add_ragdoll(&[None, Some(0), Some(1)], &nodes, Vec3::ZERO);
        if her {
            player.ragdoll = Some(doll);
        } else {
            let mut n = crate::npc::Npc::new(
                0,
                &crate::npc::tests::rig(),
                Vec3::ZERO,
                0.0,
                crate::npc::Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.ragdoll = Some(doll);
            people.npcs.push(n);
        }
        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        physics.ragdoll_debris_hits(doll);
        let block = m2_engine::LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.4, 0.2, 0.4), 500.0);
        let piece = physics.add_debris(
            &block,
            Mat4::from_translation(Vec3::new(0.5, 3.6, 0.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        let mut combat = Combat {
            hp: 100.0,
            max_hp: 120.0,
            health_clamp: true,
            ..Combat::default()
        };
        if let Some(m) = modifier
            && !looked_up
        {
            combat.debris_crushers.insert(piece, m);
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut hits = Vec::new();
        for _ in 0..180 {
            physics.step(1.0 / 60.0);
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut explosives,
            };
            let lookup =
                |d: m2_engine::DebrisId| (looked_up && d == piece).then_some(modifier).flatten();
            hits.extend(combat.limp_crushes(&mut field, lookup));
        }
        let health = if her { combat.hp } else { people.npcs[0].hp };
        (hits, health, combat.survival)
    }

    /// From the 360 code (0x8228B5F0, 0x822889F8): a crusher coming down
    /// on the limp kills through her clamp; plain debris of the same fall
    /// does no more than its hundredth.
    #[test]
    fn a_crusher_coming_down_on_the_limp_kills_through_the_clamp() {
        let (hits, hp, survival) = crushed_limp(true, Some(1000.0));
        assert!(matches!(hits.as_slice(), [(None, _, true)]), "{hits:?}");
        assert!(hp <= 0.0 && !survival, "{hp} {survival}");
        let (hits, hp, _) = crushed_limp(true, None);
        assert!(hits.iter().all(|h| !h.2), "{hits:?}");
        assert!(hp > 90.0, "{hp}");
        // A piece known only by the lookup (broken apart or knocked loose)
        // crushes the same.
        let (hits, hp, survival) = crushed_limp_by(true, Some(1000.0), true);
        assert!(matches!(hits.as_slice(), [(None, _, true)]), "{hits:?}");
        assert!(hp <= 0.0 && !survival, "{hp} {survival}");
        let (hits, hp, _) = crushed_limp(false, Some(1000.0));
        assert!(matches!(hits.as_slice(), [(Some(0), _, true)]), "{hits:?}");
        assert!(hp <= 0.0, "{hp}");
    }

    /// Hurts her by each of `hits` (damage, dealt by someone) with
    /// `combat` as set, returning her health after each.
    fn health_after(combat: &mut Combat, hits: &[(f32, bool)]) -> Vec<f32> {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        hits.iter()
            .map(|&(d, by)| {
                combat.hurt_player(&mut field, d, by.then_some(Vec3::ZERO));
                combat.hp
            })
            .collect()
    }

    /// From the 360 code (0x822889F8): the clamp holds her at 3 with one
    /// player and 1 with two, and the hit it catches turns survival on.
    #[test]
    fn the_clamp_holds_her_at_its_floor_and_starts_survival() {
        let mut c = Combat {
            hp: 20.0,
            max_hp: 120.0,
            health_clamp: true,
            ..Combat::default()
        };
        assert_eq!(health_after(&mut c, &[(5.0, true)]), [15.0]);
        assert!(!c.survival);
        assert_eq!(health_after(&mut c, &[(50.0, true)]), [3.0]);
        assert!(c.survival);
        let mut two = Combat {
            hp: 20.0,
            health_clamp: true,
            coop: true,
            ..Combat::default()
        };
        assert_eq!(health_after(&mut two, &[(50.0, true)]), [1.0]);
    }

    /// From the 360 code (0x82439B18, 0x82439B98): out of survival the
    /// blur is 0.25; in it, it beats to 2.5 and back every 0.6 s.
    #[test]
    fn survival_mode_beats_the_motion_blur() {
        assert_eq!(survival_beat(0.0), Some(0.0));
        assert!((survival_beat(0.3).unwrap() - 0.5).abs() < 1e-6);
        assert!((survival_beat(0.45).unwrap() - survival_beat(0.15).unwrap()).abs() < 1e-6);
        assert_eq!(survival_beat(0.6), None);
        let mut c = Combat::default();
        assert_eq!(c.survival_blur(0.1), MOTION_BLUR);
        c.survival = true;
        let blur: Vec<f32> = (0..12).map(|_| c.survival_blur(0.05)).collect();
        let peak = blur.iter().cloned().fold(0.0, f32::max);
        assert!((peak - 2.5).abs() < 1e-5, "{blur:?}");
        assert_eq!(
            blur[0], MOTION_BLUR,
            "at 0.05 s five times the beat is under 0.25"
        );
        // The next beat starts again 0.6 s on.
        assert!((c.survival_blur(0.3) - 2.5).abs() < 0.05);
        c.survival = false;
        assert_eq!(c.survival_blur(0.05), MOTION_BLUR);
    }

    /// From the 360 code (0x822889F8): with the clamp off, survival mode
    /// cuts hits someone dealt to a tenth; a fall still does it all.
    #[test]
    fn the_survival_check_passes() {
        assert!(super::survival_check());
    }

    /// From the 360 code (0x822889F8): riding, a hit does nothing unless
    /// her seat is `bIsPlayerVulnerable`; a crusher's gets through all the
    /// same; on foot every hit lands.
    #[test]
    fn riding_keeps_her_from_hits_but_in_a_vulnerable_seat() {
        let mut physics = Physics::new();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut explosives = [];
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        let fresh = || Combat {
            hp: 100.0,
            max_hp: 120.0,
            ..Combat::default()
        };
        field.player.driving = Some(0);
        let mut seated = fresh();
        assert_eq!(seated.hurt_player(&mut field, 10.0, Some(Vec3::ZERO)), 0.0);
        assert_eq!(seated.hp, 100.0);
        assert!(seated.hurts.is_empty());
        let mut open = Combat {
            her_seat_vulnerable: true,
            ..fresh()
        };
        assert_eq!(open.hurt_player(&mut field, 10.0, Some(Vec3::ZERO)), 10.0);
        let mut crushed = fresh();
        assert_eq!(
            crushed.hurt_player_crushed(&mut field, 10.0, Vec3::ZERO),
            10.0
        );
        field.player.driving = None;
        let mut walking = fresh();
        assert_eq!(
            walking.hurt_player(&mut field, 10.0, Some(Vec3::ZERO)),
            10.0
        );
    }

    #[test]
    fn survival_mode_cuts_hits_from_others() {
        let mut c = Combat {
            hp: 8.0,
            max_hp: 120.0,
            survival: true,
            ..Combat::default()
        };
        let after = health_after(&mut c, &[(30.0, true), (2.0, false)]);
        assert!((after[0] - 5.0).abs() < 1e-5, "{after:?}");
        assert!((after[1] - 3.0).abs() < 1e-5, "{after:?}");
        // With the clamp on the clamp decides, not the cut.
        let mut held = Combat {
            hp: 8.0,
            health_clamp: true,
            survival: true,
            ..Combat::default()
        };
        assert_eq!(health_after(&mut held, &[(4.0, true)]), [4.0]);
    }

    #[test]
    fn fuel_tanks_go_off_one_after_another() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        // As `_vzoutpost_fueltanks`: 500 health, burning below 465 by 50
        // each half second, leaving `fx_Explosion_HugeOil` (400 at its
        // heart, never under 95 within 8 m).
        let tank = |object, x| Explosive {
            entity: None,
            object,
            at: Vec3::new(x, 1.2, 40.0),
            size: 0.5,
            hp: 500.0,
            gone: false,
            row: None,
            burn: Some(BurnDown {
                below: 465.0,
                damage: 50.0,
                every: 0.5,
            }),
            burning: None,
            blast: Some(Blast {
                template: 7,
                radius: 8.0,
                damage: 400.0,
                min_damage: 95.0,
                max_force: 450.0,
                key: None,
                detail: 0,
                arc: 0.0,
                parts: None,
            }),
            damaged_at: Some(440.0),
            damaged: false,
            by_another: false,
        };
        // Two tanks 4 m apart, a third well clear of both; the first all
        // but spent.
        let mut explosives = [tank(0, 0.0), tank(1, 4.0), tank(2, 30.0)];
        explosives[0].hp = 1.0;
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        // A blast 6 m off the first, out of reach of the second.
        combat.explode_keyed(
            &mut field,
            Vec3::new(-6.0, 1.0, 40.0),
            Some(test_blast()),
            test_blast().key,
        );
        assert!(field.explosives[0].gone);
        assert_eq!(field.explosives[1].hp, 500.0);
        // The first's own blast goes off at once: 3.5 m from the second's
        // side it does 400 x (1 - 3.5 / 8) = 225, which sets it burning.
        combat.step(&mut field, Trigger::default(), dt);
        let second = field.explosives[1];
        assert!((second.hp - 275.0).abs() < 1e-3, "{}", second.hp);
        assert!(second.burning.is_some() && !second.gone);
        // 50 each half second: 6 ticks, 3 s, before it goes.
        for _ in 0..(2.9 / dt) as usize {
            combat.step(&mut field, Trigger::default(), dt);
        }
        assert!(!field.explosives[1].gone, "{}", field.explosives[1].hp);
        for _ in 0..(0.3 / dt) as usize {
            combat.step(&mut field, Trigger::default(), dt);
        }
        assert!(field.explosives[1].gone, "the first tank sets off the next");
        // The first's model collapsed; the second, worn under its 440,
        // was damaged first, then collapsed.
        assert_eq!(
            combat.explosive_states,
            [
                (0, StateFx::COLLAPSE),
                (1, StateFx::DAMAGE),
                (1, StateFx::COLLAPSE)
            ]
        );
        assert!(!field.explosives[2].gone);
        assert_eq!(field.explosives[2].hp, 500.0);
    }

    // PmcCon018: the 41 explosive barrels the scripts spawn stood
    // through every strike, as only the island's placed objects were
    // explosives. One the scripts made, as `_global_explosivebarrel_Long_
    // Hibernation` (50 health, leaving a blast; 12 m here), is built from
    // its template as the island's are, a blast beside it destroys it,
    // and its own blast then reaches the next, out of the first's reach.
    #[test]
    fn an_explosive_the_scripts_spawned_is_blasted_and_goes_off() {
        let mut db = m2_engine::Templates::default();
        let (barrel, large) = (0x8000_ab67, 0x8000_0001);
        db.durability.insert(
            barrel,
            m2_engine::durability::Durability {
                health: 50.0,
                invincible: false,
                collapse: None,
                burn: None,
            },
        );
        db.leavings.spawns.insert(barrel, vec![large]);
        db.explosions.insert(
            large,
            m2_engine::durability::Explosion {
                radius: 12.0,
                damage: 300.0,
                least: 50.0,
                force: 300.0,
                kind: 0,
            },
        );
        let spawned = |g: u32, x: f32| {
            explosive(&db, barrel, Vec3::new(x, 0.0, 40.0), SPAWNED, Some(g)).unwrap()
        };
        let mut explosives = [spawned(0x4000_029d, 0.0), spawned(0x4000_029e, 10.0)];
        assert_eq!(explosives[0].hp, 50.0);
        assert!(explosive(&db, 0x1234, Vec3::ZERO, SPAWNED, Some(1)).is_none());
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut explosives,
        };
        // A practice bomb's blast half a metre off the first.
        combat.explode_keyed(
            &mut field,
            Vec3::new(-0.5, 1.0, 40.0),
            Some(test_blast()),
            test_blast().key,
        );
        assert!(field.explosives[0].gone);
        assert!(!field.explosives[1].gone);
        // Its own blast goes off at the next step and takes the second.
        combat.step(&mut field, Trigger::default(), 1.0 / 60.0);
        assert!(field.explosives[1].gone);
        // No island model's states for either.
        assert!(combat.explosive_states.is_empty());
    }

    // A round wears an explosive by its row's cell for a `Bullet`; taken
    // below its burning health it catches, and burns down by itself.
    #[test]
    fn an_explosive_worn_below_its_burning_health_burns_down() {
        let mut e = Explosive {
            object: 0,
            entity: None,
            at: Vec3::ZERO,
            size: 1.0,
            hp: 105.0,
            gone: false,
            row: None,
            burn: Some(BurnDown {
                below: 100.0,
                damage: 8.0,
                every: 0.5,
            }),
            burning: None,
            blast: None,
            damaged_at: None,
            damaged: false,
            by_another: false,
        };
        assert!(!e.take(4.0));
        assert!(e.burning.is_none(), "still above 100");
        assert!(!e.take(2.0));
        assert_eq!(e.burning, Some(0.0), "99 of 105: alight");
        // 99 / 8: 13 ticks, 6.5 s.
        assert_eq!(e.burn.unwrap().seconds_to_burn_out(e.hp), 6.5);
        assert!(!e.burn_on(6.4));
        assert!(e.burn_on(0.1));
        assert!(e.gone);
    }

    // The shotgun's 10 rounds a shot: ten rounds go out.
    #[test]
    fn a_soldiers_shotgun_fires_its_rounds_a_shot() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), 1.0 / 60.0);
        }
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let rounds = |c: &Combat| {
            let army = |p: &&Projectile| matches!(p, Projectile::Army { .. });
            c.projectiles.iter().filter(army).count()
        };
        for (pellets, want) in [(1, 1), (10, 10)] {
            let gun = m2_engine::tuning::HandGun {
                template: 1,
                model: None,
                rate_of_fire: 90.0,
                clip: 6,
                reserve_clips: 4,
                damage: 15.0,
                damage_key: None,
                hint: None,
                pellets,
                aim_ai: 15f32.to_radians(),
                speed: 0.0,
                fall: 0.0,
                round_model: None,
            };
            let mut combat = Combat::default();
            combat.soldier_shoots_her(
                &mut physics,
                &mut player,
                &mut people,
                (&arsenal, &mut vehicles),
                Some(gun),
                5.0,
            );
            assert_eq!(rounds(&combat), want);
        }
    }

    fn test_rifle(speed: f32) -> m2_engine::tuning::HandGun {
        m2_engine::tuning::HandGun {
            template: 1,
            model: None,
            rate_of_fire: 600.0,
            clip: 30,
            reserve_clips: 4,
            damage: 15.0,
            damage_key: None,
            hint: None,
            pellets: 1,
            aim_ai: 15f32.to_radians(),
            speed,
            fall: 0.0,
            round_model: None,
        }
    }

    // A soldier's round flies at its gun's speed (0x82298208): 50 m off, a
    // 100 m/s round reaches her half a second after it is fired, and a
    // 2400 m/s one on the second 60 Hz step, not the frame it is fired.
    #[test]
    fn a_soldiers_round_reaches_her_after_its_flight() {
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        for (speed, want) in [(100.0, 30i32), (2400.0, 2)] {
            let mut people = People::default();
            let mut hit_at = None;
            // Rounds that pass her are fired again until one hits.
            'shots: for _ in 0..200 {
                let mut combat = Combat::default();
                let gun = Some(test_rifle(speed));
                combat.soldier_shoots_her(
                    &mut physics,
                    &mut player,
                    &mut people,
                    (&arsenal, &mut vehicles),
                    gun,
                    50.0,
                );
                assert_eq!(combat.hp, 100.0, "hit the frame it was fired");
                for step in 1..=120 {
                    let mut f = Field {
                        physics: &mut physics,
                        player: &mut player,
                        people: &mut people,
                        vehicles: &mut vehicles,
                        arsenal: &arsenal,
                        explosives: &mut [],
                    };
                    combat.fly(&mut f, dt);
                    if combat.hp < 100.0 {
                        hit_at = Some(step);
                        break 'shots;
                    }
                    if !combat.army_rounds_flying() {
                        break;
                    }
                }
            }
            let step = hit_at.expect("no round hit her");
            assert!((step - want).abs() <= 1, "{speed} m/s: step {step}");
        }
    }

    // Flying, a soldier's rounds hit a still target exactly as often as
    // his hitscan rounds did: each round's line passing within 0.45 m of
    // her chest is a hit, and no other.
    #[test]
    fn a_still_target_is_hit_as_often_as_by_hitscan() {
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut predicted = 0;
        let shots = 300;
        // One fight, its rounds' strays drawn in turn; she is made whole
        // after each shot.
        let mut combat = Combat::default();
        for _ in 0..shots {
            let mut people = People::default();
            combat.hp = 100.0;
            combat.soldier_shoots_her(
                &mut physics,
                &mut player,
                &mut people,
                (&arsenal, &mut vehicles),
                Some(test_rifle(2400.0)),
                60.0,
            );
            let her = combat.target(&player, true).unwrap();
            for p in &combat.projectiles {
                if let Projectile::Army { at, velocity, .. } = *p {
                    let dir = velocity.normalize();
                    let closest = at + dir * (her - at).dot(dir).max(0.0);
                    predicted += u32::from(closest.distance(her) < 0.45);
                }
            }
            for _ in 0..60 {
                let mut f = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                combat.fly(&mut f, dt);
            }
        }
        let hits = combat.tally.rounds_on_her;
        eprintln!("still target at 60 m: {hits} of {shots} hit (hitscan's line test: {predicted})");
        assert!(predicted > 0 && predicted < shots);
        assert_eq!(hits, predicted);
    }

    // A soldier leads her as the 360's fire control does (0x822C95D8,
    // 0x822D5620): watching her cross 50 m off at 20 m/s for a second, he
    // aims his 100 m/s round half a second (10 m) ahead of her, and his
    // rounds find her; aimed at her place, none do.
    #[test]
    fn a_soldier_leads_her_as_she_crosses() {
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let start = player.character.position - Vec3::X * 20.0;
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let gun = Some(test_rifle(100.0));
        let mut hits = [0; 2];
        for (k, lead) in [false, true].into_iter().enumerate() {
            let mut combat = Combat::default();
            for _ in 0..40 {
                combat.hp = 100.0;
                player.character.position = start;
                let mut people = People::default();
                people.npcs.push(crate::npc::Npc::new(
                    0,
                    &crate::npc::tests::rig(),
                    start + Vec3::new(20.0, 0.0, 50.0),
                    0.0,
                    crate::npc::Brain::Post { facing: 0.0 },
                    Some(1),
                ));
                people.npcs[0].gun = gun;
                people.npcs[0].alert = true;
                let mut f = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                let mut target = None;
                for _ in 0..60 {
                    f.player.character.position.x += 20.0 * dt;
                    target = combat.target(f.player, true);
                    f.people.npcs[0].saw_for_test(target.unwrap());
                    combat.npc_aim_step(&mut f, 0, target, dt);
                }
                // Its 0.25 s clock keeps a place every 16th 60 Hz step,
                // so three gaps are 0.8 s, read as 0.75: 21.3 m/s.
                let v = f.people.npcs[0].lead.velocity;
                assert!(
                    (v - Vec3::X * 20.0 * 0.8 * 1.333_333_4).length() < 0.1,
                    "{v}"
                );
                combat.npc_shoot(&mut f, 0, target, lead);
                for _ in 0..120 {
                    f.player.character.position.x += 20.0 * dt;
                    combat.fly(&mut f, dt);
                }
            }
            hits[k] = combat.tally.rounds_on_her;
        }
        eprintln!(
            "crossing at 20 m/s, 50 m off, 40 shots: {} hit aimed at her, {} led",
            hits[0], hits[1]
        );
        assert_eq!(hits[0], 0);
        assert!(hits[1] >= 12, "{hits:?}");
    }

    #[test]
    fn soldiers_shots_wear_her_down() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let mut people = People::default();
        let mut combat = Combat::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        for _ in 0..13 {
            combat.npc_shoot_at_for_test(
                &mut physics,
                &mut player,
                &mut people,
                &arsenal,
                &mut vehicles,
                None,
            );
        }
        assert!(combat.hp < 100.0);
        assert!(combat.down > 0.0 || combat.hp > 0.0);
        // A blast at her feet does her a fifth of what it does others (the
        // damage table's `Hero` row for an `Explosion`); a few put her
        // down.
        let at = player.character.position;
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        let before = combat.hp;
        combat.explode_keyed(&mut field, at, Some(test_blast()), test_blast().key);
        // It pushes plants too (0x82154F60): its centre, radius and force.
        let b = test_blast();
        assert_eq!(combat.foliage_blasts, [(at, b.radius, b.max_force)]);
        let lost = before - combat.hp;
        // Its distance is the average of its two rays' (0x82292778): to her
        // leg, and from half a metre up to her head.
        let d = Vec3::new(0.085, 0.825, -0.015).length();
        let blast = 100.0 * (1.0 - d / REACH);
        assert!((lost - blast * 0.2).abs() < 0.01, "{lost}");
        assert!(combat.down == 0.0 && !field.player.down);
        for _ in 0..4 {
            combat.explode_keyed(&mut field, at, Some(test_blast()), test_blast().key);
        }
        assert!(combat.down > 0.0 && player.down);
        assert_eq!(combat.target(&player, true), None);
    }

    // A soldier's round hurts her as his template's gun's does, by the
    // damage table's `Hero` row; with no gun of his own, as the Assault
    // Rifle Bullet does.
    #[test]
    fn soldiers_rounds_hurt_her_as_their_guns_do() {
        let mut data = vec![0u8; 0x48];
        let mut put = |v: u32| data.extend_from_slice(&v.to_le_bytes());
        put(1);
        put(1);
        put(m2_assets::name_hash("Hero"));
        put(m2_assets::name_hash("Bullet"));
        put(0.25f32.to_bits());
        let combat = Combat {
            damage_table: m2_engine::tuning::DamageTable::parse(&data),
            ..Combat::default()
        };
        assert!(combat.damage_table.is_some());
        let gun = m2_engine::tuning::HandGun {
            template: 1,
            model: None,
            rate_of_fire: 600.0,
            clip: 30,
            reserve_clips: 7,
            damage: 12.0,
            damage_key: None,
            hint: None,
            pellets: 1,
            aim_ai: 15f32.to_radians(),
            speed: 0.0,
            fall: 0.0,
            round_model: None,
        };
        assert_eq!(combat.npc_round(Some(gun)), 3.0);
        assert_eq!(combat.npc_round(None), NPC_DAMAGE);
    }

    // Her rounds hurt each soldier by his own `ModifierKey` row (the VZ
    // heavies' `HumanArmor` takes a quarter of a `Bullet`), the `Human`
    // row for those without one, times their round's `HeroMultiplier`;
    // and the tally
    // counts the hits and the kill.
    #[test]
    fn her_rounds_hurt_soldiers_by_their_own_row() {
        let (human, armor) = (
            m2_assets::name_hash("Human"),
            m2_assets::name_hash("HumanArmor"),
        );
        let mut data = vec![0u8; 0x48];
        let mut put = |v: u32| data.extend_from_slice(&v.to_le_bytes());
        put(2);
        put(1);
        put(human);
        put(armor);
        put(m2_assets::name_hash("Bullet"));
        put(1.0f32.to_bits());
        put(0.25f32.to_bits());
        let mut combat = Combat {
            damage_table: m2_engine::tuning::DamageTable::parse(&data),
            ..Combat::default()
        };
        let mut people = People::default();
        for modifier in [None, Some(armor)] {
            let mut n = crate::npc::Npc::new(
                0,
                &crate::npc::tests::rig(),
                Vec3::ZERO,
                0.0,
                crate::npc::Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.ai.modifier = modifier;
            n.hp = 75.0;
            people.npcs.push(n);
        }
        assert_eq!(combat.on_person(&people.npcs[0], None), 1.0);
        assert_eq!(combat.on_person(&people.npcs[1], None), 0.25);
        // The carbine's round (6 to 15 m, `HeroMultiplier` 3): a deathsquad
        // mook's 75 health goes in 5 hits.
        let kills: Vec<bool> = (0..5)
            .map(|_| combat.round_on_person(&mut people, 0, (6.0, 3.0), None, Vec3::ZERO, None))
            .collect();
        assert_eq!(kills.iter().filter(|k| **k).count(), 1);
        assert!(kills[4]);
        combat.round_on_person(&mut people, 1, (6.0, 3.0), None, Vec3::ZERO, None);
        assert!((people.npcs[1].hp - (75.0 - 6.0 * 3.0 * 0.25)).abs() < 1e-4);
        assert_eq!((combat.tally.hits, combat.tally.kills), (6, 1));
    }

    #[test]
    fn a_loadout_gives_a_gun_and_a_launcher_the_first_in_hand() {
        let of = |list: &[(&str, u32)]| -> Vec<(String, u32)> {
            list.iter().map(|&(n, r)| (n.to_owned(), r)).collect()
        };
        let hand = |list: &[&str]| -> Combat {
            let mut c = Combat::default();
            let list: Vec<String> = list.iter().map(|&n| n.to_owned()).collect();
            c.scripted_weapons(None, &list);
            c
        };
        let mut c = hand(&["Carbine", "RPG"]);
        assert_eq!(c.weapon, Weapon::Rifle);
        assert_eq!(c.launcher_rounds, Some(Rounds::of(1, 1)), "none spare");
        assert_eq!(c.held_weapons(), of(&[("Carbine", 0), ("RPG", 0)]));
        // The one in hand is first; a part of a clip is not a spare clip.
        c.weapon = Weapon::Rpg;
        c.rifle_rounds.stored = 2 * RIFLE_CLIP - 1;
        assert_eq!(c.held_weapons(), of(&[("RPG", 0), ("Carbine", 1)]));
        // The launcher first: in hand, the rifle on her back.
        let c = hand(&["RPG", "Carbine"]);
        assert_eq!(c.weapon, Weapon::Rpg);
        assert_eq!(c.rifle_rounds, Rounds::of(RIFLE_CLIP, RIFLE_CLIP));
        // Alone, it leaves no rifle to list; a gun taken up is one again.
        let mut c = hand(&["RPG"]);
        assert_eq!(c.held_weapons(), of(&[("RPG", 0)]));
        c.equip_gun(Rifle::default(), RIFLE_CLIP);
        assert_eq!(c.held_weapons(), of(&[("Carbine", 0), ("RPG", 0)]));
        // One launcher has the launcher's place: a second has none.
        let c = hand(&["RPG", "Grenade Launcher"]);
        assert_eq!(c.held_weapons(), of(&[("RPG", 0)]));
    }

    #[test]
    fn her_own_rifle_is_her_templates_until_the_scripts_hand_her_the_carbine() {
        let bullpup = m2_engine::tuning::HandGun {
            template: 0x8000_6881,
            model: Some(m2_assets::name_hash("global_weapon_bullpup")),
            rate_of_fire: 487.0,
            clip: 30,
            reserve_clips: 7,
            damage: 8.0,
            damage_key: Some(m2_assets::name_hash("Bullet")),
            hint: None,
            pellets: 1,
            aim_ai: 15f32.to_radians(),
            speed: 0.0,
            fall: 0.0,
            round_model: None,
        };
        let rifle = Rifle::of("Bullpup Rifle", &bullpup);
        assert_eq!((rifle.model, rifle.clip, rifle.spare), ("bullpup", 30, 210));
        assert!((rifle.gap - 60.0 / 487.0).abs() < 1e-6);
        let mut combat = Combat::default();
        combat.take_own_rifle(rifle);
        assert_eq!(combat.rifle_rounds.total(), 240);
        assert!(combat.own_rifle);
        // The first contract's scripts give every hero the carbine.
        combat.carbine_only();
        assert_eq!(combat.rifle, Rifle::default());
        assert!(!combat.own_rifle);
        // Its model, or the carbine's when it isn't loaded.
        let arsenal = Arsenal::default();
        assert!(arsenal.hers(&combat.rifle).is_none());
    }

    #[test]
    fn the_crosshair_finds_a_soldier_off_to_the_side() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::new(17.0, 1.0, 18.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        ));
        for _ in 0..30 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            player.update(&physics, Default::default(), dt);
        }
        let chest = people.npcs[0].chest();
        player.aim_crosshair_at(chest);
        let hit = Combat::aim_probe(&physics, &people, &player);
        assert!(
            matches!(hit, Some((_, Some(0)))),
            "{hit:?} eye {} chest {chest}",
            player.eye()
        );
    }

    // Her round that strikes a `Car` goes on 2 m into it and hits the
    // rider seated there (the 360's 0x8228BFA8, 0x8228BD70); a rocket's
    // doesn't, nor one into a vehicle of another row; two of 60 kill a
    // rider of 100.
    #[test]
    fn her_rounds_go_on_into_a_car_and_kill_its_rider() {
        use m2_engine::tuning::VehicleTuning;
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let spec = crate::npc::tests::tank(VehicleTuning {
            key: Some(m2_assets::name_hash("Car")),
            ..VehicleTuning::default()
        });
        let id = physics.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        physics.step(dt);
        let mut vehicles = vec![ParkedVehicle {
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
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
            fake_wheels: None,
        }];
        let mut player = Player::new(0.0, 0.0, 30.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let seat = m2_assets::name_hash("seat_driver");
        let from = Vec3::new(8.0, 1.0, 0.0);
        let dir = Vec3::NEG_X;
        let t = physics
            .cast_ray_vehicle(from, dir, 20.0, None)
            .map(|h| h.0)
            .expect("the hull is struck");
        // The rider sits just inside the side the round strikes.
        combat.rider_spots.push(RiderSpot {
            vehicle: 0,
            prop: None,
            seat,
            frame: Mat4::from_translation(Vec3::new(8.0 - t - 1.0, 0.0, 0.0)),
            body: m2_engine::weapons::SeatedBody::READ,
            hp: 100.0,
            exposed: false,
        });
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        let rocket = Some(m2_assets::name_hash("Rocket"));
        combat.round_into_riders(&mut field, (from, dir, t), 60.0, rocket);
        assert_eq!(combat.rider_spots[0].hp, 100.0);
        combat.round_into_riders(&mut field, (from, dir, t), 60.0, None);
        assert_eq!(combat.rider_spots[0].hp, 40.0);
        assert!(combat.rider_kills.is_empty());
        combat.round_into_riders(&mut field, (from, dir, t), 60.0, None);
        assert_eq!(combat.rider_kills, vec![(0, seat)]);
        // Into an `Armor` row a `Bullet` doesn't go.
        field.vehicles[0].spec.tuning.key = Some(m2_assets::name_hash("Armor"));
        combat.rider_spots[0].hp = 100.0;
        combat.round_into_riders(&mut field, (from, dir, t), 60.0, None);
        assert_eq!(combat.rider_spots[0].hp, 100.0);
    }

    // A `bIsRiderVulnerable` seat keeps its rider's body in the world (360
    // 0x822A0958 removes the others' bodies): her round's way meets that
    // rider's seated capsule like anyone's, nearest first, within its reach;
    // a sheltered or dead rider isn't met.
    #[test]
    fn her_round_meets_an_exposed_rider_only() {
        let spot = |seat: u32, x: f32, exposed: bool, hp: f32| RiderSpot {
            vehicle: 0,
            prop: None,
            seat,
            frame: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            body: m2_engine::weapons::SeatedBody::READ,
            hp,
            exposed,
        };
        // The capsule runs about 1.07..1.55 m up the seat: aim at 1.3 m.
        let from = Vec3::new(-10.0, 1.3, -0.2428);
        let dir = Vec3::X;
        let spots = [spot(1, 0.0, true, 100.0), spot(2, 3.0, true, 100.0)];
        let (k, s) = exposed_rider_hit(&spots, from, dir, 50.0).expect("met");
        assert_eq!(k, 0);
        // Met where her way comes nearest the capsule's spine (as
        // `ray_capsule` takes every capsule cast here).
        assert!((s - 10.0159).abs() < 0.05, "{s}");
        // Not within its reach (it struck something nearer).
        assert!(exposed_rider_hit(&spots, from, dir, 5.0).is_none());
        // Sheltered riders: their bodies left the world.
        let sheltered = [spot(1, 0.0, false, 100.0)];
        assert!(exposed_rider_hit(&sheltered, from, dir, 50.0).is_none());
        // A dead rider is passed by; the one behind is met.
        let spots = [spot(1, 0.0, true, 0.0), spot(2, 3.0, true, 100.0)];
        assert_eq!(
            exposed_rider_hit(&spots, from, dir, 50.0).map(|h| h.0),
            Some(1)
        );
        // Above the capsule she misses.
        let over = Vec3::new(-10.0, 2.5, -0.2428);
        assert!(exposed_rider_hit(&spots, over, dir, 50.0).is_none());
    }

    // ChiCon001's ZTZ98 (`Armor`): a rifle `Bullet` never goes into it
    // (0x8228BFA8), but its gunner's seat 0xb7b967d0 is rider-vulnerable,
    // so her flying rounds strike him and kill him, which empties the seat.
    #[test]
    fn her_rounds_kill_a_tanks_exposed_gunner() {
        let mut physics = crate::npc::tests::ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        let seat = 0xb7b9_67d0;
        combat.rider_spots.push(RiderSpot {
            vehicle: 0,
            prop: None,
            seat,
            frame: Mat4::from_translation(Vec3::new(0.0, 2.0, 30.0)),
            body: m2_engine::weapons::SeatedBody::READ,
            hp: 10.0,
            exposed: true,
        });
        let target = Vec3::new(0.0159, 2.0 + 1.3, 30.0 - 0.2428);
        let from = Vec3::new(0.0, 3.3, 0.0);
        let mut steps = 0;
        for _ in 0..2 {
            combat.projectiles.push(Projectile::Bullet {
                at: from,
                velocity: (target - from).normalize() * 340.0,
                flown: 0.0,
                shot: Shot {
                    ammo: None,
                    damage: 6.0,
                    firing: 1,
                    round: Round::Bullet,
                },
            });
            while combat
                .projectiles
                .iter()
                .any(|p| matches!(p, Projectile::Bullet { .. }))
            {
                let mut field = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                combat.fly(&mut field, dt);
                steps += 1;
                assert!(steps < 120, "it never struck");
            }
        }
        assert_eq!(combat.rider_kills, vec![(0, seat)]);
        assert!(combat.rider_spots[0].hp <= 0.0);
    }

    /// A gunner on emplaced gun 7, standing at `x`, of `hp` health.
    fn gunner(x: f32, hp: f32) -> RiderSpot {
        RiderSpot {
            vehicle: usize::MAX,
            prop: Some((7, 0x4000_0211)),
            seat: 0x3a7f_35d1,
            frame: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            body: m2_engine::weapons::SeatedBody::READ,
            hp,
            exposed: true,
        }
    }

    // Play of 2026-12-24: the soldier at an outpost's heavy MG was drawn
    // only, so nothing could hit him and he stood through an explosion.
    #[test]
    fn a_blast_kills_the_gunner_of_an_emplaced_gun() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 60.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        // His gun's box about him stops no ray of the blast.
        physics.add_static(
            StaticKey::Entity(7),
            &m2_engine::CollisionShape::cuboid(Vec3::splat(0.6)),
            Vec3::new(0.0, 0.9, 0.0),
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let near = Vec3::new(2.0, 0.5, 0.0);
        let mut blast = |combat: &mut Combat, at: Vec3| {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.explode_keyed(&mut field, at, Some(test_blast()), test_blast().key);
        };
        combat.rider_spots = vec![gunner(0.0, 50.0)];
        blast(&mut combat, Vec3::new(40.0, 0.5, 0.0));
        assert_eq!(combat.rider_spots[0].hp, 50.0, "out of its reach");
        blast(&mut combat, near);
        assert_eq!(combat.gunner_kills, [(0x4000_0211, true)]);
        assert!(combat.rider_kills.is_empty());
        // Dead, he doesn't die again; a soldier's blast isn't hers.
        blast(&mut combat, near);
        assert_eq!(combat.gunner_kills.len(), 1);
        combat.rider_spots = vec![gunner(0.0, 50.0)];
        combat.blame = Blame::NotHers;
        let kills = combat.tally.kills;
        blast(&mut combat, near);
        assert_eq!(combat.gunner_kills[1], (0x4000_0211, false));
        assert_eq!(combat.tally.kills, kills);
        // Held invincible by either scripts' host she takes nothing; he
        // does all the same.
        for hijack in [false, true] {
            let mut combat = Combat {
                invincible: !hijack,
                hijack_invincible: hijack,
                hijack_vehicle: hijack.then_some(0),
                rider_spots: vec![gunner(0.0, 50.0)],
                ..Combat::default()
            };
            blast(&mut combat, near);
            assert_eq!(combat.gunner_kills, [(0x4000_0211, true)]);
            assert_eq!(combat.hp, combat.max_hp);
        }
    }

    /// The gunner of an emplaced gun another's strike kills is not her kill,
    /// and she says nothing of it.
    #[test]
    fn a_gunner_anothers_strike_kills_is_not_her_kill() {
        for others in [true, false] {
            let mut combat = Combat {
                rider_spots: vec![gunner(0.0, 50.0)],
                ..Combat::default()
            };
            let mut field = Field {
                physics: &mut ground(),
                player: &mut Player::new(200.0, 0.0, 0.0, None),
                people: &mut People::default(),
                vehicles: &mut Vec::new(),
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            let was = others.then(|| combat.by_another(&field));
            let near = Vec3::new(2.0, 0.5, 0.0);
            combat.explode_keyed(&mut field, near, Some(test_blast()), None);
            combat.hers_again(&mut field, was);
            assert_eq!(combat.gunner_kills, [(0x4000_0211, !others)]);
            let said = combat.take_remarks();
            assert_eq!(said.is_empty(), others, "{said:?}");
        }
    }

    // A soldier whose gun's own spawner seated him at it (`Emplaced MG DB`)
    // dies to a blast and to her rounds as any other; his gun, between him
    // and the blast, stops none of it, though it would for a passer-by.
    #[test]
    fn a_blast_and_her_rounds_kill_a_soldier_seated_at_a_gun() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut people = People::default();
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 0.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        ));
        for _ in 0..30 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
        }
        let fresh = people.npcs.remove(0);
        physics.add_static(
            StaticKey::Entity(7),
            &m2_engine::CollisionShape::cuboid(Vec3::new(2.0, 2.0, 0.3)),
            Vec3::new(0.0, 1.0, 0.85),
            Quat::IDENTITY,
        );
        physics.step(dt);
        let mut player = Player::new(0.0, 0.0, 60.0, None);
        let arsenal = Arsenal::default();
        // Health left to him of 50, at gun `at_gun`.
        let mut left = |at_gun, act: &dyn Fn(&mut Combat, &mut Field<'_>)| {
            let mut people = People::default();
            let mut n = Npc::new(
                0,
                &rig(),
                fresh.character.position,
                0.0,
                Brain::Post { facing: 0.0 },
                Some(1),
            );
            n.landed = true;
            n.hp = 50.0;
            n.at_gun = at_gun;
            people.npcs.push(n);
            let mut combat = Combat::default();
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &arsenal,
                explosives: &mut [],
            };
            act(&mut combat, &mut field);
            let n = &people.npcs[0];
            assert_eq!(n.alive, n.hp > 0.0);
            n.hp
        };
        let near = Vec3::new(0.0, 1.0, 2.5);
        let blast = |c: &mut Combat, f: &mut Field<'_>| {
            c.explode_keyed(f, near, Some(test_blast()), test_blast().key);
        };
        // The satellite bomb's frag: no `Detail`, what stands between
        // stops it.
        let frag = |c: &mut Combat, f: &mut Field<'_>| {
            let hers = (1.0, m2_assets::name_hash("BulletLarge"), None);
            c.harm(f, near, (20.0, 100.0), 0.0, (true, None), hers);
        };
        assert!(left(Some(7), &blast) <= 0.0);
        assert!(left(Some(7), &frag) <= 0.0);
        assert_eq!(left(None, &frag), 50.0, "the gun is cover to others");
        // Her rounds, from behind him.
        let chest = fresh.chest();
        let rounds = |c: &mut Combat, f: &mut Field<'_>| {
            for _ in 0..2 {
                c.projectiles.push(Projectile::Bullet {
                    at: chest - Vec3::Z * 5.0,
                    velocity: Vec3::Z * 300.0,
                    flown: 0.0,
                    shot: Shot {
                        ammo: None,
                        damage: 30.0,
                        firing: 0,
                        round: Round::Bullet,
                    },
                });
            }
            for _ in 0..5 {
                c.fly(f, dt);
            }
        };
        assert!(left(Some(7), &rounds) <= 0.0);
    }

    // Her rounds meet him as they do a rider in an exposed seat.
    #[test]
    fn her_rounds_kill_the_gunner_of_an_emplaced_gun() {
        let mut combat = Combat {
            rider_spots: vec![gunner(0.0, 10.0)],
            ..Combat::default()
        };
        let from = Vec3::new(-10.0, 1.3, -0.2428);
        let hit = exposed_rider_hit(&combat.rider_spots, from, Vec3::X, 50.0);
        assert_eq!(hit.map(|h| h.0), Some(0));
        for _ in 0..2 {
            combat.hurt_rider(0, 6.0, m2_assets::name_hash("Bullet"), "strikes");
        }
        assert_eq!(combat.gunner_kills, [(0x4000_0211, true)]);
    }

    // A round whose step takes it out of the world is gone with that step
    // (0x82298CD0), hers and a soldier's: cut short at the world's edge,
    // they lay there for good.
    #[test]
    fn rounds_end_at_the_worlds_edge() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut combat = Combat::default();
        let at = Vec3::new(0.0, 100.0, WORLD_HALF - 1.0);
        let velocity = Vec3::Z * 30.0;
        combat.projectiles.push(Projectile::Bullet {
            at,
            velocity,
            flown: 0.0,
            shot: Shot {
                ammo: None,
                damage: 1.0,
                firing: 0,
                round: Round::Bullet,
            },
        });
        combat.projectiles.push(Projectile::Army {
            at,
            velocity,
            flown: 0.0,
            round: ArmyRound {
                from: at,
                spawn: None,
                shooter: 0,
                gun: None,
                at_her: false,
            },
        });
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut [],
            arsenal: &arsenal,
            explosives: &mut [],
        };
        // Half a metre a step: in the world after one, out of it by the third.
        let mut left = Vec::new();
        for _ in 0..3 {
            combat.fly(&mut f, 1.0 / 60.0);
            left.push(combat.projectiles.len());
        }
        assert_eq!((left[0], left[2]), (2, 0), "{left:?}");
    }

    // Her round flies (the 360 has no hitscan): the carbine's at 340 m/s
    // (300 `Velocity` x `HumanBoost`, no `MaxVelocity` cap) reaches a
    // soldier 100 m off in about 0.29 s, and hurts him by its damage at
    // the distance flown.
    #[test]
    fn her_round_flies_to_a_soldier_at_its_speed() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 100.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        ));
        for _ in 0..30 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
        }
        people.npcs[0].hp = 1000.0;
        let ammo = m2_engine::weapons::Ammo {
            template: 1,
            velocity: 340.0 / 1.2,
            max_velocity: 300.0,
            human_boost: 1.2,
            gravity: 0.0,
            noise: None,
            damage: 6.0,
            damage_min: 3.0,
            falloff: (15.0, 50.0),
            dropoff: 0.1,
            hero: 1.0,
            key: None,
            blast: None,
            timer: None,
            timer_blast: None,
            homing: None,
            model: None,
            sticky: false,
        };
        assert!((bullet_speed(Some(ammo)) - 340.0).abs() < 1e-3);
        let mut combat = Combat::default();
        let from = Vec3::new(0.0, 1.0, 0.0);
        let target = people.npcs[0].chest();
        combat.projectiles.push(Projectile::Bullet {
            at: from,
            velocity: (target - from).normalize() * bullet_speed(Some(ammo)),
            flown: 0.0,
            shot: Shot {
                ammo: Some(ammo),
                damage: 6.0,
                firing: 1,
                round: Round::Bullet,
            },
        });
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut steps = 0;
        while combat
            .projectiles
            .iter()
            .any(|p| matches!(p, Projectile::Bullet { .. }))
        {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.fly(&mut field, dt);
            steps += 1;
            assert!(steps < 60, "it never struck");
        }
        let t = steps as f32 * dt;
        assert!((0.27..0.32).contains(&t), "{t} s");
        // It struck him.
        let lost = 1000.0 - people.npcs[0].hp;
        assert!(lost > 0.0, "{lost}");
    }

    // From the 360 code (0x82295BD0 -> 0x82187B78): in the world up to
    // and on its box's faces, 4096 m from the origin on each axis.
    #[test]
    fn a_projectile_is_in_the_world_up_to_its_box() {
        assert!(in_world(Vec3::ZERO));
        // A round's reach is to the box's face along its way (0x82296660):
        // no 400 m cap, and straight up it stops at the top.
        assert!((round_reach(Vec3::ZERO, Vec3::X) - 4096.0).abs() < 1e-3);
        assert!((round_reach(Vec3::new(4000.0, 0.0, 0.0), Vec3::X) - 96.0).abs() < 1e-3);
        assert!((round_reach(Vec3::Y, Vec3::Y) - 4095.0).abs() < 1e-3);
        let corner = Vec3::new(1.0, 0.0, 1.0).normalize();
        assert!((round_reach(Vec3::ZERO, corner) - 4096.0 * std::f32::consts::SQRT_2).abs() < 1e-1);
        assert_eq!(round_reach(Vec3::new(5000.0, 0.0, 0.0), Vec3::X), 0.0);
        assert!(in_world(Vec3::new(4096.0, -4096.0, 4096.0)));
        assert!(!in_world(Vec3::new(4096.5, 0.0, 0.0)));
        assert!(!in_world(Vec3::new(0.0, 5000.0, 0.0)));
        assert!(!in_world(Vec3::new(0.0, 0.0, -4097.0)));
    }

    #[test]
    fn a_lobbed_round_comes_down_where_it_is_aimed() {
        let g = m2_engine::physics::WORLD_GRAVITY;
        let from = Vec3::new(0.0, 1.5, 0.0);
        for scale in [1.0, 0.65] {
            for to in [
                Vec3::new(0.0, 0.0, 25.0),
                Vec3::new(10.0, 4.0, 10.0),
                Vec3::new(0.0, -6.0, 3.0),
            ] {
                let v = lob_round(from, to, LOB_SPEED, scale).expect("in reach");
                assert!((v.length() - LOB_SPEED).abs() < 1e-3);
                // Flown by the ordnance step, it passes within a hand of
                // the mark.
                let (mut at, mut vel, mut closest) = (from, v, f32::MAX);
                for _ in 0..4000 {
                    (at, vel) = m2_engine::ordnance::step(at, vel, scale, g, 0.001);
                    closest = closest.min(at.distance(to));
                }
                assert!(closest < 0.15, "{scale} {to}: {closest}");
                // The lower arc: no higher than it need be.
                assert!(v.y < LOB_SPEED * 0.75, "{to}: {v}");
            }
        }
        // Beyond its reach (pi/2 v^2/g, about 70 m on the level at 20 m/s):
        // nothing; then it is lobbed as far as it goes.
        assert!(lob_round(from, Vec3::new(0.0, 0.0, 90.0), LOB_SPEED, 1.0).is_none());
        let far = farthest(Vec3::Z * 60.0, LOB_SPEED);
        assert!((far.y - far.z).abs() < 1e-4 && far.x == 0.0);
        // A round of no scale is aimed straight.
        let to = Vec3::new(0.0, 0.0, 30.0);
        let v = lob_round(from, to, LOB_SPEED, 0.0).unwrap();
        assert!((v.normalize() - (to - from).normalize()).length() < 1e-5);
    }

    /// From the 360 code: a launcher's clip is changed as the rifle's is
    /// (0x82284FA0, 0x82285548): spent, it changes by itself through her
    /// reload clip, not at once on the last shot; the clip fills when the
    /// change is done (`Gun_ReloadDone` 0x82285118).
    #[test]
    fn the_launcher_changes_clips_as_the_rifle_does() {
        let mut combat = Combat::default();
        combat.equip(Weapon::GrenadeLauncher, 18);
        combat.weapon = Weapon::GrenadeLauncher;
        let size = combat.launcher.clip.max(1);
        combat.launcher_rounds = Some(Rounds {
            clip: 1,
            stored: size,
        });
        assert!(combat.spend_launcher_round());
        // Spent: nothing loaded until the change.
        assert_eq!(combat.launcher_rounds.map(|r| r.clip), Some(0));
        assert!(!combat.spend_launcher_round());
        combat.reload = 0.0;
        assert!(combat.change_clip(Trigger::default(), true, 0.1));
        // The caller sets its length from her reload clip.
        combat.changing = Some(1.1);
        assert!(!combat.change_clip(Trigger::default(), true, 1.0));
        assert_eq!(combat.launcher_rounds.map(|r| r.clip), Some(0));
        combat.change_clip(Trigger::default(), true, 0.2);
        assert!(combat.changing.is_none());
        assert_eq!(combat.launcher_rounds.map(|r| r.clip), Some(size));
    }

    /// A smoke the scripts handed her, still to be thrown, is a weapon of
    /// its own (0x82290898): the rifle she has taken up and emptied
    /// changes its clip all the same (0x82284FA0 reads only the gun in
    /// her hands), and the smoke is still hers to throw.
    #[test]
    fn a_smoke_waiting_to_be_thrown_holds_back_no_reload() {
        let mut combat = Combat::default();
        combat.carbine_only();
        combat.take_ammo(Weapon::Rifle, 45);
        combat.rifle_rounds.clip = 0;
        combat.reload = 0.0;
        combat.to_throw = true;
        assert!(combat.change_clip(Trigger::default(), true, 0.1));
        assert!(combat.changing.is_some());
        assert!(combat.to_throw);
    }

    #[test]
    fn the_rifle_changes_clips_when_asked_or_empty() {
        let mut combat = Combat::default();
        combat.carbine_only();
        combat.take_ammo(Weapon::Rifle, 45);
        combat.rifle_rounds.clip = 10;
        let ask = Trigger {
            reload: true,
            ..Default::default()
        };
        // Not while driving.
        assert!(!combat.change_clip(ask, false, 0.1));
        assert!(combat.changing.is_none());
        // Nor (360 code, 0x82284FA0) before its shot timer has run out.
        combat.reload = 0.05;
        assert!(!combat.change_clip(ask, true, 0.1));
        combat.reload = 0.0;
        // Started: her reload clip is played for it (playtest 8).
        assert!(combat.change_clip(ask, true, 0.1));
        assert!(combat.changing.is_some());
        for _ in 0..30 {
            assert!(!combat.change_clip(Trigger::default(), true, 0.1));
        }
        assert_eq!(
            combat.rifle_rounds,
            Rounds {
                clip: 30,
                stored: 25
            }
        );
        // Empty, it changes by itself; with nothing to spare, it can't.
        combat.rifle_rounds.clip = 0;
        combat.change_clip(Trigger::default(), true, 0.1);
        assert!(combat.changing.is_some());
        combat.changing = None;
        combat.rifle_rounds = Rounds::default();
        combat.change_clip(ask, true, 0.1);
        assert!(combat.changing.is_none());
    }

    #[test]
    fn an_emplaced_gun_turns_and_tilts_only_as_far_as_its_turret() {
        // `Emplaced MG (VZ)`'s `Turret`: -90..90 degrees round, -20..30 up.
        let clamp = |dir: Vec3| {
            turret_clamp(
                dir,
                0.0,
                (-90f32.to_radians(), 90f32.to_radians()),
                (-20f32.to_radians(), 30f32.to_radians()),
            )
        };
        // Ahead and a little to the side: as asked.
        let ahead = Vec3::new(0.3, 0.1, 1.0).normalize();
        assert!(clamp(ahead).distance(ahead) < 1e-5);
        // Behind it: as far round as it goes, to the nearer side.
        let back = clamp(Vec3::new(0.2, 0.0, -1.0).normalize());
        assert!(back.distance(Vec3::X) < 1e-5, "{back}");
        // Straight up: tilted its most.
        let up = clamp(Vec3::new(0.0, 1.0, 0.01).normalize());
        assert!((up.y.asin().to_degrees() - 30.0).abs() < 1e-3, "{up}");
    }

    #[test]
    fn the_item_in_her_hand_is_the_explosive_she_throws_on_the_hand_bcook_picks() {
        let ammo = |template| Ammo {
            template,
            velocity: 0.0,
            max_velocity: 0.0,
            human_boost: 1.0,
            gravity: 0.0,
            noise: None,
            damage: 0.0,
            damage_min: 0.0,
            falloff: (0.0, 0.0),
            dropoff: 1.0,
            hero: 1.0,
            key: None,
            blast: None,
            timer: None,
            timer_blast: None,
            homing: None,
            model: None,
            sticky: false,
        };
        let thrown = |template, cook, detonator, model| Throwable {
            template,
            name: String::new(),
            model,
            ammo: ammo(template + 1),
            max: 4,
            speeds: [0.0; 3],
            pitches: [0.0; 3],
            throw_angle: 0.0,
            cook,
            detonator,
            detonator_model: None,
            planted: None,
            gravity_scale: m2_engine::weapons::DEFAULT_GRAVITY_SCALE,
            icon: None,
        };
        let mut combat = Combat::default();
        combat.set_thrown(
            thrown(20, false, None, None),
            Some(thrown(30, true, Some(40), Some(7))),
            None,
        );
        assert_eq!(
            combat.item_to_hold(),
            Some(HeldItem {
                what: Flying::Grenade,
                left: false
            })
        );
        combat.explosive = 1;
        assert_eq!(
            combat.item_to_hold(),
            Some(HeldItem {
                what: Flying::Charge(Some(7)),
                left: true
            })
        );
        // A designator nobody described shows nothing.
        combat.throwing_designator = true;
        assert_eq!(combat.item_to_hold(), None);
        // Her C4's detonator model is the one held up to set it off.
        assert_eq!(combat.detonator_model(), None);
        if let Some(Some(c4)) = combat.throwables.get_mut(1) {
            c4.detonator_model = Some(9);
        }
        assert_eq!(combat.detonator_model(), Some(9));
        // Her stock pays for it once, as it appears in her hand.
        combat.charges = 2;
        combat.take_due_ammo();
        assert_eq!(combat.charges, 2);
        combat.ammo_due = true;
        combat.take_due_ammo();
        combat.take_due_ammo();
        assert_eq!(combat.charges, 1);
    }

    // #1558's check line: in hand from early in the grab to the release,
    // with no gap, and going from the raised hand.
    #[test]
    fn a_throws_check_line_passes_only_when_the_item_stays_in_the_raised_hand() {
        let left = Some(HeldItem {
            what: Flying::Grenade,
            left: true,
        });
        let mut w = ThrowWatch::default();
        w.step(false);
        for _ in 0..40 {
            w.step(true);
        }
        assert!(w.line(left, Some(true)).starts_with("throw-check: PASS"));
        assert!(w.line(left, Some(false)).starts_with("throw-check: FAIL"));
        assert!(w.line(None, Some(true)).starts_with("throw-check: FAIL"));
        let mut gap = w;
        gap.step(false);
        gap.step(true);
        assert!(gap.line(left, Some(true)).starts_with("throw-check: FAIL"));
        let mut late = ThrowWatch::default();
        for _ in 0..=ThrowWatch::LATE {
            late.step(false);
        }
        late.step(true);
        assert!(late.line(left, Some(true)).starts_with("throw-check: FAIL"));
    }

    // #1558: without a grab before it, the throw itself puts the grenade
    // in her hand (on its `bCook` hand's attach point, the left for the
    // game's grenade) from the wind-up until it goes, paid for once; one
    // the grab put there stays as it is.
    #[test]
    fn a_throw_without_a_grab_puts_the_grenade_in_her_hand_as_it_begins() {
        let mut combat = Combat::default();
        let grenade = Throwable {
            template: 1,
            name: "Grenade".into(),
            model: None,
            ammo: Ammo {
                template: 2,
                velocity: 0.0,
                max_velocity: 0.0,
                human_boost: 1.0,
                gravity: 0.0,
                noise: None,
                damage: 0.0,
                damage_min: 0.0,
                falloff: (0.0, 0.0),
                dropoff: 1.0,
                hero: 1.0,
                key: None,
                blast: None,
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
            },
            max: 9,
            speeds: [0.0; 3],
            pitches: [0.0; 3],
            throw_angle: 0.0,
            cook: true,
            detonator: None,
            detonator_model: None,
            planted: None,
            gravity_scale: m2_engine::weapons::DEFAULT_GRAVITY_SCALE,
            icon: None,
        };
        combat.set_thrown(grenade, None, None);
        combat.grenades = 3;
        combat.ammo_due = true;
        assert_eq!(combat.held_item(), None);
        combat.throw_started(0.4);
        assert!(combat.grenade_in_hand());
        let in_hand = Some(HeldItem {
            what: Flying::Grenade,
            left: true,
        });
        assert_eq!(combat.held_item(), in_hand);
        assert_eq!(combat.grenades, 2);
        // Already in her hand from the grab: nothing more taken.
        combat.ammo_due = true;
        combat.throw_started(0.4);
        assert_eq!(combat.held_item(), in_hand);
        assert_eq!(combat.grenades, 2);
        // A template without `bCook` sits in her right hand.
        let mut right = Combat::default();
        if let Some(Some(g)) = combat.throwables.first() {
            right.set_thrown(
                Throwable {
                    cook: false,
                    ..g.clone()
                },
                None,
                None,
            );
        }
        right.throw_started(0.4);
        assert_eq!(
            right.held_item(),
            Some(HeldItem {
                what: Flying::Grenade,
                left: false,
            })
        );
        // The scripts' smoke is in her hand too, its own model on its own
        // hand, and the explosives box counts it: one until it is in her
        // hand, none then, her grenades again once it has gone.
        let mut smoke = combat.throwables[0].clone().unwrap();
        smoke.name = "Smoke Designator".into();
        smoke.ammo.model = Some(77);
        smoke.icon = Some(5);
        let mut calling = Combat {
            smoke: Some(Smoke::of("Smoke Designator", Some(&smoke))),
            to_throw: true,
            grenades: 0,
            ..Combat::default()
        };
        assert_eq!(calling.explosive_shown(), ("Smoke Designator", 1, Some(5)));
        calling.to_throw = false;
        calling.throwing_designator = true;
        calling.throw_started(0.4);
        assert_eq!(
            calling.held_item(),
            Some(HeldItem {
                what: Flying::Charge(Some(77)),
                left: true,
            })
        );
        assert_eq!(calling.explosive_shown().1, 0);
        calling.throwing_designator = false;
        calling.throw_in = None;
        assert_eq!(calling.explosive_shown(), ("Grenade", 0, None));
        // One nobody described holds nothing.
        let mut designator = Combat {
            throwing_designator: true,
            ..Combat::default()
        };
        designator.throw_started(0.4);
        assert_eq!(designator.held_item(), None);
    }

    /// A step of the fight with her on foot (or not) in an empty world.
    fn step_alone(combat: &mut Combat, player: &mut Player, trigger: Trigger) {
        let mut physics = crate::npc::tests::ground();
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles: Vec<ParkedVehicle> = Vec::new();
        let mut field = Field {
            physics: &mut physics,
            player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut field, trigger, 1.0 / 60.0);
    }

    /// A step of the game's: her own, then the fight's, in an empty world.
    fn step_both(
        combat: &mut Combat,
        player: &mut Player,
        intent: crate::player::Intent,
        trigger: Trigger,
    ) {
        player.update(&crate::npc::tests::ground(), intent, 1.0 / 60.0);
        step_alone(combat, player, trigger);
    }

    /// Her on her feet with a rifle or a launcher in her hands, both full.
    fn armed(weapon: Weapon) -> (Combat, Player) {
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        // Her body: a jump is followed on its rig.
        player.model = Some((crate::npc::tests::empty_model(), crate::npc::tests::rig()));
        let launcher = Rifle::launcher(match weapon {
            Weapon::Rifle => Weapon::Rpg,
            w => w,
        });
        let mut combat = Combat {
            weapon,
            second: Some(launcher.slot()),
            launcher_rounds: Some(Rounds { clip: 6, stored: 0 }),
            launcher,
            rifle_rounds: Rounds {
                clip: 30,
                stored: 0,
            },
            ..Combat::default()
        };
        for _ in 0..10 {
            step_both(
                &mut combat,
                &mut player,
                Default::default(),
                Trigger::default(),
            );
        }
        assert!(player.landed && player.lets_fire());
        (combat, player)
    }

    fn shots(combat: &Combat) -> u32 {
        combat.fired.rifle + combat.fired.rockets + combat.fired.lobbed
    }

    const HELD: Trigger = Trigger {
        fire: true,
        reload: false,
        aim: false,
        throw: false,
        throw_held: false,
        melee: false,
        select: None,
        next_explosive: false,
        detonate: false,
        seat: false,
        support: false,
        support_down: false,
        pda: false,
    };

    /// Fire held through a jump and through a fall: running fire stops, no
    /// shot leaves until she is on her feet, and it goes on there, at the
    /// gun's own rate (no shots saved up in the air).
    #[test]
    fn a_held_trigger_fires_nothing_in_a_jump_or_a_fall_and_again_after() {
        for weapon in [Weapon::Rifle, Weapon::Rpg, Weapon::GrenadeLauncher] {
            for falls in [false, true] {
                let (mut combat, mut player) = armed(weapon);
                step_both(&mut combat, &mut player, Default::default(), HELD);
                assert_eq!(shots(&combat), 1, "{weapon:?}");
                // The gun is ready again: only the jump holds it.
                combat.reload = 0.0;
                let jump = crate::player::Intent {
                    jump: !falls,
                    ..Default::default()
                };
                if falls {
                    player.character.position.y += 6.0;
                    player.character.grounded = false;
                    // Until she counts as falling, the gun still fires.
                    while player.lets_fire() {
                        player.update(&crate::npc::tests::ground(), jump, 1.0 / 60.0);
                    }
                }
                step_both(&mut combat, &mut player, jump, HELD);
                assert!(!player.lets_fire());
                let mut off = 1;
                while !player.lets_fire() {
                    assert_eq!(shots(&combat), 1, "{weapon:?} {falls} step {off}");
                    assert!(!player.firing);
                    step_both(&mut combat, &mut player, Default::default(), HELD);
                    off += 1;
                    assert!(off < 300, "never down");
                }
                assert!(off > 10, "{off} steps off her feet");
                assert_eq!(shots(&combat), 2, "{weapon:?} {falls}: one, as she may");
            }
        }
    }

    /// A blast's stagger that carries her over an edge, fire held: no shot
    /// in it, nor in the fall it ends in, and one again on her feet. On
    /// level ground she may fire as soon as it is over.
    #[test]
    fn a_stagger_over_an_edge_ends_in_a_fall_that_holds_her_fire() {
        for edge in [false, true] {
            let (mut combat, _) = armed(Weapon::Rifle);
            let (physics, mut player) = crate::player::tests::stagger_scene();
            // In the scene's own world, whose floor she stands on.
            let step = |combat: &mut Combat, player: &mut Player| {
                player.update(&physics, Default::default(), 1.0 / 60.0);
                step_alone(combat, player, HELD);
            };
            step_alone(&mut combat, &mut player, Trigger::default());
            assert!(player.stagger(&crate::player::tests::blast(Vec3::Z), false));
            if edge {
                player.character.position.y += 40.0;
                player.character.grounded = false;
            }
            step(&mut combat, &mut player);
            let mut steps = 0;
            while player.driven.is_some() {
                assert_eq!(shots(&combat), 0, "edge {edge}, in the stagger");
                step(&mut combat, &mut player);
                steps += 1;
                assert!(steps < 120, "it ends");
            }
            assert_eq!(player.lets_fire(), !edge);
            if edge {
                // Longer than a step off a ledge may last.
                for i in 0..20 {
                    assert!(!player.character.grounded, "step {i}");
                    assert!(!player.lets_fire(), "step {i} of the fall");
                    assert_eq!(shots(&combat), 0, "step {i} of the fall");
                    step(&mut combat, &mut player);
                }
                continue;
            }
            step(&mut combat, &mut player);
            assert!(shots(&combat) > 0, "she fires again");
        }
    }

    /// A pull in the air that is let go again there fires nothing later.
    #[test]
    fn a_trigger_let_go_in_the_air_fires_nothing_on_landing() {
        let (mut combat, mut player) = armed(Weapon::Rifle);
        let jump = crate::player::Intent {
            jump: true,
            ..Default::default()
        };
        step_both(&mut combat, &mut player, jump, HELD);
        for _ in 0..120 {
            step_both(
                &mut combat,
                &mut player,
                Default::default(),
                Trigger::default(),
            );
        }
        assert!(player.lets_fire());
        assert_eq!(shots(&combat), 0);
    }

    /// The thrown weapon's button and the detonator are held off with the
    /// gun; the press is lost, and works again on her feet.
    #[test]
    fn no_grenade_and_no_detonator_in_a_jump() {
        let (mut combat, mut player) = armed(Weapon::Rifle);
        combat.grenades = 2;
        let press = Trigger {
            throw: true,
            ..Trigger::default()
        };
        let jump = crate::player::Intent {
            jump: true,
            ..Default::default()
        };
        step_both(&mut combat, &mut player, jump, press);
        assert!(!player.lets_fire());
        assert_eq!(combat.fired.grenades, 0);
        for _ in 0..120 {
            step_both(
                &mut combat,
                &mut player,
                Default::default(),
                Trigger::default(),
            );
        }
        assert_eq!(combat.fired.grenades, 0, "the press in the air is lost");
        step_both(&mut combat, &mut player, Default::default(), press);
        assert_eq!(combat.fired.grenades, 1);
        // The detonator goes with it; aim, reload and bash stay hers.
        let all = Trigger {
            detonate: true,
            throw: true,
            aim: true,
            reload: true,
            melee: true,
            ..HELD
        };
        let left = all.in_action(false);
        assert!(!left.fire && !left.throw && !left.detonate);
        assert!(left.aim && left.reload && left.melee);
        let whole = all.in_action(true);
        assert!(whole.fire && whole.throw && whole.detonate);
    }

    /// Her off her feet by a fall of 6 m, `trigger` held all the while:
    /// until she may not fire.
    fn falls_off(combat: &mut Combat, player: &mut Player, trigger: Trigger) {
        player.character.position.y += 6.0;
        player.character.grounded = false;
        for _ in 0..60 {
            step_both(combat, player, Default::default(), trigger);
            if !player.lets_fire() {
                return;
            }
        }
        panic!("still on her feet");
    }

    /// Then `trigger` until she may fire again, and a second more.
    fn lands(combat: &mut Combat, player: &mut Player, trigger: Trigger) {
        let mut off = 0;
        while !player.lets_fire() {
            step_both(combat, player, Default::default(), trigger);
            off += 1;
            assert!(off < 300, "never down");
        }
        for _ in 0..60 {
            step_both(combat, player, Default::default(), trigger);
        }
    }

    /// Jump pressed all through a grab and a hold, tapped or held down: she
    /// stays on her feet, no grenade is lost, and letting go of the button
    /// throws the one in her hand. Then she jumps again.
    #[test]
    fn a_jump_pressed_with_a_grenade_in_hand_costs_none_and_it_is_thrown() {
        let press = Trigger {
            throw: true,
            throw_held: true,
            ..Trigger::default()
        };
        let held = Trigger {
            throw: false,
            ..press
        };
        let jump = crate::player::Intent {
            jump: true,
            ..Default::default()
        };
        // From the grab's first step, and once she holds it.
        for from in [0, 40] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            crate::player::tests::give_grab(&mut player);
            combat.set_thrown(a_grenade(), None, None);
            combat.grenades = 2;
            step_both(&mut combat, &mut player, Default::default(), press);
            for i in 0..60 {
                let intent = if i >= from { jump } else { Default::default() };
                step_both(&mut combat, &mut player, intent, held);
                assert!(player.lets_fire() && !player.in_jump(), "step {i}");
                assert!(combat.grab_pending, "step {i}");
            }
            assert!(combat.held_item().is_some());
            assert_eq!((combat.fired.grenades, combat.grenades), (0, 1));
            lands(&mut combat, &mut player, Trigger::default());
            assert_eq!((combat.fired.grenades, combat.grenades), (1, 1));
            step_both(&mut combat, &mut player, jump, Trigger::default());
            assert!(player.in_jump(), "thrown, she jumps");
        }
    }

    /// A grenade taken in hand on the ground, then a fall, the button let go
    /// in the air or held on to the ground: nothing is thrown, the grenade
    /// is spent, and a new press throws the next.
    #[test]
    fn a_grenade_in_hand_is_lost_unthrown_in_a_fall() {
        let press = Trigger {
            throw: true,
            throw_held: true,
            ..Trigger::default()
        };
        let held = Trigger {
            throw: false,
            ..press
        };
        for let_go_in_the_air in [true, false] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            crate::player::tests::give_grab(&mut player);
            combat.set_thrown(a_grenade(), None, None);
            combat.grenades = 2;
            let what = format!("let go in the air {let_go_in_the_air}");
            step_both(&mut combat, &mut player, Default::default(), press);
            for _ in 0..45 {
                step_both(&mut combat, &mut player, Default::default(), held);
            }
            assert!(combat.grab_pending && player.grabbing.is_some(), "{what}");
            // Its clip put it in her hand and took it from her count.
            assert!(combat.held_item().is_some(), "{what}");
            assert_eq!(combat.grenades, 1, "{what}");
            falls_off(&mut combat, &mut player, held);
            assert_eq!(combat.throw_state(), "none", "{what}");
            assert_eq!(player.grabbing, None, "{what}");
            assert_eq!(combat.held_item(), None, "{what}");
            if !let_go_in_the_air {
                lands(&mut combat, &mut player, held);
            }
            lands(&mut combat, &mut player, Trigger::default());
            assert_eq!(combat.fired.grenades, 0, "{what}");
            assert_eq!(combat.grenades, 1, "{what}: that one is spent");
            step_both(&mut combat, &mut player, Default::default(), press);
            lands(&mut combat, &mut player, Trigger::default());
            assert_eq!(combat.fired.grenades, 1, "{what}: a new press throws");
            assert_eq!(combat.grenades, 0, "{what}");
        }
    }

    /// Off her feet before the grenade appeared in her hand: none is
    /// spent. A smoke cut short so stays hers to throw.
    #[test]
    fn a_grab_cut_by_a_fall_before_its_grenade_appears_costs_none() {
        for smoke in [false, true] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            crate::player::tests::give_grab(&mut player);
            combat.grenades = 1;
            combat.grab_pending = true;
            combat.ammo_due = !smoke;
            combat.throwing_designator = smoke;
            combat.smoke = smoke.then(|| Smoke::of("Smoke Designator", None));
            // In the grab, its clip's event missed so far.
            player.grabbing = Some(0.05);
            let held = Trigger {
                throw_held: true,
                ..Trigger::default()
            };
            falls_off(&mut combat, &mut player, held);
            lands(&mut combat, &mut player, Trigger::default());
            assert_eq!((combat.fired.grenades, combat.grenades), (0, 1));
            assert!(!combat.ammo_due && !combat.throwing_designator);
            assert_eq!(combat.to_throw, smoke);
        }
    }

    /// A throw under way as she falls, a detonation as she jumps: their
    /// clips' events, met in the air, let nothing go and set nothing off.
    #[test]
    fn a_throw_or_a_detonation_under_way_ends_off_her_feet() {
        for falls in [false, true] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            if falls {
                falls_off(&mut combat, &mut player, Trigger::default());
            }
            combat.throw_in = Some(0.4);
            player.throwing = Some(0.1);
            let (_, rig) = player.model.as_mut().unwrap();
            rig.posted.push("releasegrenade".to_owned());
            step_alone(&mut combat, &mut player, Trigger::default());
            assert_eq!(combat.fired.grenades, u32::from(!falls));
            assert_eq!(combat.throw_state(), "none");
        }
        for jump in [false, true] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            combat.projectiles.push(Projectile::Charge {
                id: 1,
                ammo: 30,
                at: Vec3::new(50.0, 0.0, 0.0),
                velocity: Vec3::ZERO,
                model: None,
                stuck: true,
                blast: None,
                timer: f32::INFINITY,
                mine: None,
                fall: 1.0,
            });
            combat.detonate_pending = true;
            let intent = crate::player::Intent {
                jump,
                ..Default::default()
            };
            player.update(&crate::npc::tests::ground(), intent, 1.0 / 60.0);
            // Its clip is still playing, and now meets its event.
            player.detonating = Some((0, 0.1));
            let (_, rig) = player.model.as_mut().unwrap();
            rig.posted.push("fireweapon".to_owned());
            step_alone(&mut combat, &mut player, Trigger::default());
            assert_eq!(combat.projectiles.len(), usize::from(jump));
            assert!(!combat.detonate_pending);
            assert_eq!(player.detonating.is_none(), jump);
        }
    }

    /// Her grenades, with nothing to them but being thrown.
    fn a_grenade() -> Throwable {
        Throwable {
            template: 20,
            name: "Grenade".to_owned(),
            model: None,
            ammo: Ammo {
                template: 21,
                velocity: 0.0,
                max_velocity: 0.0,
                human_boost: 1.0,
                gravity: 0.0,
                noise: None,
                damage: 0.0,
                damage_min: 0.0,
                falloff: (0.0, 0.0),
                dropoff: 1.0,
                hero: 1.0,
                key: None,
                blast: None,
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
            },
            max: MAX_GRENADES,
            speeds: [0.0; 3],
            pitches: [0.0; 3],
            throw_angle: 0.0,
            cook: false,
            detonator: None,
            detonator_model: None,
            planted: None,
            gravity_scale: m2_engine::weapons::DEFAULT_GRAVITY_SCALE,
            icon: None,
        }
    }

    /// A clip's `fireweapon` fires what she holds on her feet, and nothing
    /// in a jump (what she was firing is put away as it begins).
    #[test]
    fn a_clips_fire_event_in_a_jump_fires_nothing() {
        for jump in [false, true] {
            let (mut combat, mut player) = armed(Weapon::Rifle);
            let intent = crate::player::Intent {
                jump,
                ..Default::default()
            };
            player.update(&crate::npc::tests::ground(), intent, 1.0 / 60.0);
            assert_eq!(player.lets_fire(), !jump);
            let (_, rig) = player.model.as_mut().unwrap();
            rig.posted.push("fireweapon".to_owned());
            step_alone(&mut combat, &mut player, Trigger::default());
            assert_eq!(shots(&combat), u32::from(!jump));
        }
    }

    /// A smoke whose throw is cut short, in the grab or in the throw, is
    /// hers to throw again at once: it neither goes out as her next
    /// grenade nor stays half thrown.
    #[test]
    fn a_smoke_throw_cut_short_leaves_the_smoke_hers_and_nothing_under_way() {
        for (grab, knocked) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut player = Player::new(0.0, 0.0, 0.0, None);
            player.landed = true;
            let mut combat = Combat {
                smoke: Some(Smoke::of("Smoke Designator", None)),
                throwing_designator: true,
                grab_pending: grab,
                throw_in: (!grab).then_some(0.4),
                ..Combat::default()
            };
            // Her clips stopped under it (the water does, getting in too);
            // knocked down, a grab still loops.
            if knocked {
                combat.down = 1.0;
                player.grabbing = grab.then_some(0.2);
            }
            step_alone(&mut combat, &mut player, Trigger::default());
            assert_eq!(combat.throw_state(), "none", "{grab} {knocked}");
            assert_eq!(player.grabbing, None);
            assert!(!combat.throwing_designator);
            assert!(combat.to_throw);
            assert_eq!(combat.explosive_shown().0, "Smoke Designator");
            assert_eq!(combat.held_item(), None);
            assert!(combat.thrown.is_empty());
        }
    }

    /// A marker of designator `name`, thrown and named by the scripts.
    fn thrown_marker(name: &str) -> (Combat, Player) {
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        let mut combat = Combat {
            smoke: Some(Smoke::of(name, None)),
            to_throw: true,
            ..Combat::default()
        };
        let throw = Trigger {
            throw: true,
            ..Trigger::default()
        };
        step_alone(&mut combat, &mut player, throw);
        combat.thrown[0].guid = Some(77);
        (combat, player)
    }

    /// Whether `fx` is of the template called `name`.
    fn shows(fx: &GameFx, name: &str) -> bool {
        match &fx.template {
            FxTemplate::Name(n) => n.eq_ignore_ascii_case(name),
            FxTemplate::Hash(h) => *h == m2_assets::name_hash(name),
            FxTemplate::Id(_) => false,
        }
    }

    /// A thrown smoke has no smoke of its own (its template carries no
    /// effect); the scripts start the call's colour on it, and take it away
    /// with the grenade. The red `FlareSmoke` is only a beacon's stand-in.
    #[test]
    fn a_thrown_smoke_smokes_in_the_scripts_colour_only() {
        let (mut combat, mut player) = thrown_marker("Smoke Designator");
        for _ in 0..180 {
            step_alone(&mut combat, &mut player, Trigger::default());
        }
        assert!(
            combat.game_fx.is_empty(),
            "smokes before the scripts say: {:?}",
            combat.game_fx
        );
        let green = m2_assets::name_hash("global_particle_flaresmoke_green");
        assert!(!combat.marker_smokes(78, green), "not her marker");
        assert!(combat.marker_smokes(77, green));
        assert_eq!(combat.game_fx.len(), 1);
        let fx = &combat.game_fx[0];
        assert!(shows(fx, "global_particle_flaresmoke_green"));
        assert_eq!(fx.at, combat.thrown[0].at);
        assert_eq!(fx.owner.map(|o| o.0), Some(prop_owner(77)));
        assert_eq!(combat.marker_gone(77), Some(green));
        assert!(combat.thrown.is_empty());
        assert_eq!(combat.marker_gone(77), None);

        let (mut combat, mut player) = thrown_marker("Beacon Designator");
        for _ in 0..180 {
            step_alone(&mut combat, &mut player, Trigger::default());
        }
        assert!(!combat.game_fx.is_empty());
        assert!(combat.game_fx.iter().all(|fx| shows(fx, fx::MARKER)));
    }

    /// A refused call leaves its colour's fainter smoke; other spawns show
    /// nothing here.
    #[test]
    fn a_refused_calls_smoke_is_shown_in_its_colour() {
        let mut combat = Combat::default();
        let at = Vec3::new(1.0, 2.0, 3.0);
        assert!(!combat.smoke_spawned("Supply Drop (GL)", at));
        assert!(combat.game_fx.is_empty());
        for name in fx::MARKER_SMOKES {
            assert!(combat.smoke_spawned(name, at));
            let fx = combat.game_fx.pop().unwrap();
            assert!(shows(&fx, name) && fx.at == at && fx.hold.is_none());
        }
    }

    /// Thrown for good, the smoke is not hers again: the box counts her
    /// grenades and the next throw is a grenade's.
    #[test]
    fn a_smoke_thrown_is_not_given_back() {
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        let mut combat = Combat {
            smoke: Some(Smoke::of("Smoke Designator", None)),
            to_throw: true,
            ..Combat::default()
        };
        // No clips here: it goes at the press.
        let throw = Trigger {
            throw: true,
            ..Trigger::default()
        };
        step_alone(&mut combat, &mut player, throw);
        assert_eq!(combat.thrown.len(), 1);
        for _ in 0..5 {
            step_alone(&mut combat, &mut player, Trigger::default());
        }
        assert!(!combat.to_throw && !combat.throwing_designator);
        assert_eq!(combat.throw_state(), "none");
        assert_eq!(combat.explosive_shown().0, "Grenade");
    }

    /// Her weapons put away mid-throw (0x823252E0 clears her thrown
    /// choice): no grab, throw or smoke is left for when they come back.
    #[test]
    fn weapons_put_away_mid_throw_leave_no_throw_behind() {
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        player.grabbing = Some(0.2);
        let mut combat = Combat {
            smoke: Some(Smoke::of("Smoke Designator", None)),
            throwing_designator: true,
            grab_pending: true,
            ammo_due: true,
            ..Combat::default()
        };
        combat.put_weapons_away();
        step_alone(&mut combat, &mut player, Trigger::default());
        assert_eq!(player.grabbing, None);
        assert_eq!(combat.throw_state(), "none");
        assert!(!combat.throwing_designator && !combat.ammo_due && !combat.to_throw);
        assert_eq!(combat.explosive_shown().0, "Grenade");
    }

    #[test]
    fn a_pickup_refills_the_weapons_she_carries_by_their_ammunition() {
        let ammo = |template| Ammo {
            template,
            velocity: 0.0,
            max_velocity: 0.0,
            human_boost: 1.0,
            gravity: 0.0,
            damage: 0.0,
            damage_min: 0.0,
            falloff: (0.0, 0.0),
            dropoff: 1.0,
            hero: 1.0,
            key: None,
            blast: None,
            timer: None,
            timer_blast: None,
            homing: None,
            model: None,
            sticky: false,
            noise: None,
        };
        let mut combat = Combat {
            carbine: Rifle {
                template: Some(10),
                ammo: Some(ammo(11)),
                ..Rifle::default()
            },
            ..Combat::default()
        };
        combat.set_thrown(
            Throwable {
                template: 20,
                name: "Grenade".to_owned(),
                model: None,
                ammo: ammo(21),
                max: MAX_GRENADES,
                speeds: [0.0; 3],
                pitches: [0.0; 3],
                throw_angle: 0.0,
                cook: false,
                detonator: None,
                detonator_model: None,
                planted: None,
                gravity_scale: m2_engine::weapons::DEFAULT_GRAVITY_SCALE,
                icon: None,
            },
            None,
            None,
        );
        combat.carbine_only();
        // A record per kind of ammunition: the carbine's 3 clips, 2
        // grenades, and rounds for a launcher she doesn't carry.
        let records = [(99, 5), (11, 3), (21, 2), (31, 4)];
        let fires = |_: Option<u32>, fires: Option<u32>, ammo: u32| fires == Some(ammo);
        let refill = combat.refill(&records, fires);
        assert_eq!(
            refill,
            Refill {
                rifle: 90,
                grenades: 2,
                ..Refill::default()
            }
        );
        assert!(combat.can_use(refill, 0.0));
        combat.take_supplies(refill, 0.0);
        assert_eq!(
            combat.rifle_rounds,
            Rounds {
                clip: 30,
                stored: 90
            }
        );
        assert_eq!(combat.grenades, 2);
        // Ammunition for none of hers gives nothing; a weapon's own link
        // (`takes` by its template) counts as well as what it fires.
        assert!(!combat.can_use(combat.refill(&[(99, 5)], fires), 0.0));
        combat.launcher = Rifle {
            template: Some(30),
            ammo: Some(ammo(32)),
            ..Rifle::launcher(Weapon::GrenadeLauncher)
        };
        combat.second = Some(Weapon::GrenadeLauncher);
        combat.launcher_rounds = Some(Rounds::default());
        let own =
            |w: Option<u32>, f: Option<u32>, a: u32| f == Some(a) || (w == Some(30) && a == 31);
        assert_eq!(combat.refill(&records, own).launcher, 24);
        // Full, the rifle's rounds leave the pickup lying.
        combat.rifle_rounds.stored = combat.rifle.spare;
        let rifle_only = combat.refill(&[(11, 1)], fires);
        assert!(!combat.can_use(rifle_only, 0.0));
    }

    /// A made-up thrown weapon: `template`, firing `template + 1`.
    pub(crate) fn thrown_weapon(template: u32, name: &str, max: u32, icon: u32) -> Throwable {
        Throwable {
            template,
            name: name.to_owned(),
            model: None,
            ammo: Ammo {
                template: template + 1,
                velocity: 0.0,
                max_velocity: 0.0,
                human_boost: 1.0,
                gravity: 0.0,
                damage: 0.0,
                damage_min: 0.0,
                falloff: (0.0, 0.0),
                dropoff: 1.0,
                hero: 1.0,
                key: None,
                blast: None,
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
                noise: None,
            },
            max,
            speeds: [10.0; 3],
            pitches: [-45.0, 0.0, 45.0],
            throw_angle: 0.0,
            cook: false,
            detonator: (name == "C4").then_some(99),
            detonator_model: None,
            planted: None,
            gravity_scale: m2_engine::weapons::DEFAULT_GRAVITY_SCALE,
            icon: Some(icon),
        }
    }

    // Playtest 2026-12-24: with no grenades and no C4 the switch did
    // nothing, and the HUD kept the grenade's icon with C4 chosen. The C4
    // is a weapon she carries, none left or not.
    #[test]
    fn she_switches_between_grenades_and_c4_with_none_and_throws_each() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        combat.set_thrown(
            thrown_weapon(20, "Grenade", 9, 1),
            Some(thrown_weapon(30, "C4", 5, 2)),
            Some(thrown_weapon(40, "Proximity Mine", 5, 3)),
        );
        combat.carbine_only();
        combat.carry_thrown(["Carbine", "Grenade", "C4"]);
        let mut step = |combat: &mut Combat, trigger: Trigger| {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, trigger, dt);
        };
        let switch = Trigger {
            next_explosive: true,
            ..Trigger::default()
        };
        let throw = Trigger {
            throw: true,
            ..Trigger::default()
        };
        let charges = |c: &Combat| c.charges_lying().count();
        let grenades = |c: &Combat| {
            c.projectiles
                .iter()
                .filter(|p| matches!(p, Projectile::Grenade { .. }))
                .count()
        };
        // None of either: the switch still goes round the two she carries
        // (not the mines), and nothing is thrown.
        assert_eq!(combat.explosive_shown(), ("Grenade", 0, None));
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown(), ("C4", 0, Some(2)));
        step(&mut combat, throw);
        assert_eq!(charges(&combat), 0);
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown().0, "Grenade");
        // One of each: each thrown as itself, the count down by one.
        combat.grenades = 1;
        combat.charges = 1;
        step(&mut combat, throw);
        assert_eq!((grenades(&combat), charges(&combat)), (1, 0));
        assert_eq!((combat.grenades, combat.charges), (0, 1));
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown(), ("C4", 1, Some(2)));
        combat.reload = 0.0;
        step(&mut combat, throw);
        assert_eq!(charges(&combat), 1);
        assert_eq!((combat.grenades, combat.charges), (0, 0));
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown().0, "Grenade");
        // A grenade grabbed is a grenade thrown: no switch in between.
        combat.grab_pending = true;
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown().0, "Grenade");
        // Without C4 among her weapons there is nothing to switch to.
        combat.grab_pending = false;
        combat.carry_thrown(["Carbine", "Grenade"]);
        step(&mut combat, switch);
        assert_eq!(combat.explosive_shown().0, "Grenade");
    }

    // `Human.SetFireLock` (the shooting gallery, PmcCon031-034, before its
    // start): locked, the trigger fires nothing; freed, it fires again.
    // `Player.SetScopeEnabled(p, false)`: no scope while it holds.
    #[test]
    fn a_fire_lock_holds_her_fire_and_scopes_can_be_turned_off() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        combat.equip(Weapon::GrenadeLauncher, 18);
        player.aim_crosshair_at(Vec3::new(0.0, 0.0, 20.0));
        let mut step = |combat: &mut Combat, player: &mut Player, trigger: Trigger| {
            let mut field = Field {
                physics: &mut physics,
                player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, trigger, dt);
        };
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        let pulls = |combat: &mut Combat,
                     player: &mut Player,
                     step: &mut dyn FnMut(&mut Combat, &mut Player, Trigger)| {
            let before = combat.launcher_rounds;
            for k in 0..120 {
                let t = if k % 2 == 0 { fire } else { Trigger::default() };
                step(combat, player, t);
            }
            before != combat.launcher_rounds
        };
        combat.fire_lock = true;
        assert!(!pulls(&mut combat, &mut player, &mut step), "locked");
        combat.fire_lock = false;
        assert!(pulls(&mut combat, &mut player, &mut step), "freed");

        let zoom = m2_engine::binocular_camera::ZoomParams {
            min: 4.0,
            max: 8.0,
            rate: 2.0,
            start: 4.0,
            continuous: false,
        };
        combat.rifle.scope = Some(zoom);
        combat.weapon = Weapon::Rifle;
        assert_eq!(combat.scope(), Some(zoom));
        combat.scope_off = true;
        assert_eq!(combat.scope(), None);
    }

    #[test]
    fn a_thrown_grenade_lands_without_bouncing_and_slides_to_rest() {
        // 12 m/s, 45° down onto flat ground: the speed into the ground is
        // lost (restitution 0) and friction takes 0.3 of it off the rest.
        let s = 12.0 * std::f32::consts::FRAC_1_SQRT_2;
        let v = touch(Vec3::new(s, -s, 0.0), Vec3::Y);
        assert_eq!(v.y, 0.0);
        assert!((v.x - s * (1.0 - THROWN_FRICTION)).abs() < 1e-4, "{v}");
        // Moving away from a surface it is unchanged.
        let up = Vec3::new(1.0, 2.0, 0.0);
        assert_eq!(touch(up, Vec3::Y), up);
        // Straight down: it stops dead.
        assert_eq!(touch(Vec3::new(0.0, -5.0, 0.0), Vec3::Y), Vec3::ZERO);
        // Sliding on the ground at 3 m/s, gravity's pull each sixtieth
        // slows it at 0.3 g: still in v / (0.3 g) ≈ 1.02 s.
        let dt = 1.0 / 60.0;
        let mut v = Vec3::new(3.0, 0.0, 0.0);
        let mut ticks = 0;
        while v.x > 0.0 {
            v.y -= m2_engine::physics::GRAVITY * dt;
            v = touch(v, Vec3::Y);
            ticks += 1;
            assert!(ticks < 120);
        }
        assert_eq!(v.y, 0.0);
        assert!((61..=62).contains(&ticks), "{ticks}");
    }

    #[test]
    fn the_grenade_launcher_takes_the_rpgs_place_and_runs_out() {
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        assert!(player.landed);
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat::default();
        // Taken from the crate with 3 clips: the RPG is left behind, with
        // its rockets (its template's clip of 1 and 3 more).
        assert_eq!(
            combat.equip(Weapon::GrenadeLauncher, 18),
            Some((Weapon::Rpg, 1 + RPG_SPARE))
        );
        assert_eq!(combat.weapon, Weapon::GrenadeLauncher);
        assert_eq!(
            combat.launcher_rounds,
            Some(Rounds {
                clip: 6,
                stored: 12
            })
        );
        // The launcher key takes up what is in the launcher's place.
        let mut step = |combat: &mut Combat, player: &mut Player, trigger: Trigger| {
            let mut field = Field {
                physics: &mut physics,
                player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, trigger, dt);
        };
        for select in [Weapon::Rifle, Weapon::Rpg] {
            let trigger = Trigger {
                select: Some(select),
                ..Trigger::default()
            };
            step(&mut combat, &mut player, trigger);
        }
        assert_eq!(combat.weapon, Weapon::GrenadeLauncher);
        // At the ground 20 m ahead: the rounds come down there, a clip at
        // a time, until all 18 are gone.
        let mark = Vec3::new(0.0, 0.0, 20.0);
        player.aim_crosshair_at(mark);
        let fire = Trigger {
            fire: true,
            ..Trigger::default()
        };
        // One round a pull (its `FireType`): the trigger pulled and let go,
        // the crosshair kept on the mark (aimed in, the camera sits lower:
        // [`Player::foot_rig`]).
        for k in 0..(60.0 * 30.0) as usize {
            let t = if k % 2 == 0 { fire } else { Trigger::default() };
            player.aim_crosshair_at(mark);
            step(&mut combat, &mut player, t);
        }
        assert_eq!(combat.launcher_rounds, Some(Rounds::default()));
        assert_eq!(combat.blasts, 18);
        let last = combat.last_blast.unwrap();
        assert!(last.with_y(0.0).distance(mark) < 1.0, "{last}");
        let lobs = combat
            .take_sounds()
            .iter()
            .filter(|s| matches!(s, Sound::Lob { .. }))
            .count();
        assert_eq!(lobs, 18);
        assert!(!combat.second_loaded());
        // More rounds go with it, two clips beyond the one at most (a
        // rocket pickup's 20 clips); the RPG taken back leaves it, with
        // them.
        let rockets = Refill {
            launcher: 120,
            ..Refill::default()
        };
        assert!(combat.can_use(rockets, 0.0));
        combat.take_supplies(rockets, 0.0);
        assert_eq!(combat.launcher_rounds.map(Rounds::total), Some(12));
        assert!(!combat.can_use(rockets, 0.0));
        combat.launcher_rounds = Some(Rounds::default());
        combat.take_ammo(Weapon::GrenadeLauncher, 6);
        assert!(combat.second_loaded());
        assert_eq!(
            combat.equip(Weapon::Rpg, 0),
            Some((Weapon::GrenadeLauncher, 6))
        );
        assert_eq!(
            (combat.second, combat.launcher_rounds),
            (Some(Weapon::Rpg), Some(Rounds::of(1 + RPG_SPARE, 1)))
        );
        // Landed with the carbine alone: the launcher key does nothing, and
        // the crate's launcher leaves nothing behind.
        combat.carbine_only();
        let mut step = |combat: &mut Combat, trigger: Trigger| {
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            combat.step(&mut field, trigger, dt);
        };
        let two = Trigger {
            select: Some(Weapon::Rpg),
            ..Trigger::default()
        };
        step(&mut combat, two);
        assert_eq!(combat.weapon, Weapon::Rifle);
        assert_eq!(combat.equip(Weapon::GrenadeLauncher, 18), None);
        assert_eq!(combat.second, Some(Weapon::GrenadeLauncher));
    }

    #[test]
    fn rays_hit_capsules_they_pass_close_to() {
        let a = Vec3::new(0.0, 0.25, 10.0);
        let seg = Vec3::Y * 1.45;
        // Straight at the chest.
        let t = ray_capsule(Vec3::new(0.0, 1.2, 0.0), Vec3::Z, a, seg, 0.3).unwrap();
        assert!((t - 10.0).abs() < 0.01, "{t}");
        // A metre wide.
        assert!(ray_capsule(Vec3::new(1.0, 1.2, 0.0), Vec3::Z, a, seg, 0.3).is_none());
        // Over the head.
        assert!(ray_capsule(Vec3::new(0.0, 2.5, 0.0), Vec3::Z, a, seg, 0.3).is_none());
        // Behind the shooter.
        assert!(ray_capsule(Vec3::new(0.0, 1.2, 20.0), Vec3::Z, a, seg, 0.3).is_none());
    }

    // A soldier's rocket from over his shoulder (chest + 0.4 m) starts on
    // his own capsule's top: it passes through him, as the 360's projectile
    // skips its owner, and meets the next one along.
    #[test]
    fn a_soldiers_rocket_passes_through_him() {
        let physics = Physics::new();
        let mut people = People::default();
        for (k, z) in [(1, 0.0), (2, 10.0)] {
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let at = Vec3::new(0.0, 0.0, z);
            let mut n = crate::npc::Npc::new(0, &crate::npc::tests::rig(), at, 0.0, post, Some(k));
            n.landed = true;
            people.npcs.push(n);
        }
        let shoulder = people.npcs[0].chest() + Vec3::Y * 0.4;
        let hit = |skip| cast_shot(&physics, &people, shoulder, Vec3::Z, 30.0, skip, None);
        assert_eq!(hit(None).and_then(|h| h.1), Some(0), "meets him at once");
        let (d, who) = hit(Some(0)).expect("the next one");
        assert_eq!(who, Some(1));
        assert!(d > 9.0, "{d}");
    }
    // A round meets a standing person's proxy capsule (0x82296940, the
    // ragdoll's bodies out of the world while they stand): 0.4 m round,
    // feet to 1.8 m, by default; their template's when it has one.
    #[test]
    fn a_round_meets_a_standing_persons_proxy_capsule() {
        let physics = Physics::new();
        let mut people = People::default();
        let post = crate::npc::Brain::Post { facing: 0.0 };
        let mut n = crate::npc::Npc::new(
            0,
            &crate::npc::tests::rig(),
            Vec3::new(0.0, 0.0, 10.0),
            0.0,
            post,
            Some(1),
        );
        n.landed = true;
        people.npcs.push(n);
        let hit = |from: Vec3| {
            cast_shot(&physics, &people, from, Vec3::Z, 30.0, None, None).and_then(|h| h.1)
        };
        // 0.35 m off his middle: within 0.4 (the old 0.3 missed it).
        assert_eq!(hit(Vec3::new(0.35, 1.0, 0.0)), Some(0));
        assert_eq!(hit(Vec3::new(0.45, 1.0, 0.0)), None);
        // Over his head (1.75 m) it still meets the top of the capsule.
        assert_eq!(hit(Vec3::new(0.0, 1.75, 0.0)), Some(0));
        assert_eq!(hit(Vec3::new(0.0, 1.85, 0.0)), None);
        // A template's thinner capsule.
        let motion = m2_engine::on_foot::HumanMotion {
            capsule_radius: 0.25,
            ..Default::default()
        };
        people.npcs[0].motion = motion;
        let hit = |from: Vec3| {
            cast_shot(&physics, &people, from, Vec3::Z, 30.0, None, None).and_then(|h| h.1)
        };
        assert_eq!(hit(Vec3::new(0.35, 1.0, 0.0)), None);
    }

    /// PmcCon001 hands her an Assault Rifle, not the first contract's
    /// carbine: it is the gun in the rifle's place, one clip in and none
    /// spare until the scripts give her its reserve; nothing else.
    #[test]
    fn scripted_rifle_replaces_the_carbine_with_one_clip() {
        let mut combat = Combat {
            carbine: Rifle {
                name: "Carbine".to_owned(),
                clip: 30,
                ..Rifle::default()
            },
            grenades: 4,
            ..Combat::default()
        };
        combat.scripted_rifle(Rifle {
            name: "Assault Rifle".to_owned(),
            clip: 25,
            ..Rifle::default()
        });
        assert_eq!(combat.rifle.name, "Assault Rifle");
        assert_eq!(
            combat.rifle_rounds,
            Rounds {
                clip: 25,
                stored: 0
            }
        );
        assert_eq!(combat.grenades, 0);
        assert_eq!(combat.weapon, Weapon::Rifle);
        assert!(combat.second.is_none());
    }

    #[test]
    fn a_shot_is_heard_out_to_120_m() {
        assert!((shot_loudness(0.0) - 1.0).abs() < 1e-6);
        assert!(shot_loudness(119.0) > 0.0);
        assert_eq!(shot_loudness(121.0), 0.0);
        // Louder than a half within 30 m.
        assert!(shot_loudness(29.9) > 0.5);
        assert!(shot_loudness(30.1) < 0.5);
    }

    #[test]
    fn gunfire_flags_civilians_within_20_m_to_panic() {
        // The 360's shot message (0x82305438): civilians within 20 m of
        // the shot are flagged, forced; those further aren't.
        let mut people = People::default();
        for (k, d) in [(1, 15.0), (2, 25.0)] {
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let at = Vec3::new(d, 0.0, 0.0);
            let mut n = crate::npc::Npc::new(0, &crate::npc::tests::rig(), at, 0.0, post, Some(k));
            n.soldier = false;
            people.npcs.push(n);
        }
        alarm(&mut people, Vec3::ZERO);
        assert!(people.npcs[0].panic_flag.is_some(), "15 m: flagged");
        assert!(people.npcs[1].panic_flag.is_none(), "25 m: not");
    }

    // Her round and a soldier's through the game's own path for a round:
    // the casualty says a shot and whose.
    #[test]
    fn a_round_that_kills_a_civilian_is_the_shooters_casualty() {
        for army in [false, true] {
            let mut physics = crate::npc::tests::ground();
            let mut player = Player::new(60.0, 0.0, 0.0, None);
            let mut people = People::default();
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let at = Vec3::new(0.0, 0.0, 10.0);
            let rig = crate::npc::tests::rig();
            let mut n = crate::npc::Npc::new(0, &rig, at, 0.0, post, Some(1));
            n.hp = 100.0;
            n.soldier = false;
            people.npcs.push(n);
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            let mut combat = Combat::default();
            combat.round_strikes(
                &mut field,
                super::DirectHit {
                    from: Vec3::Y,
                    dir: Vec3::Z,
                    d: 10.0,
                    who: Some(0),
                    damage: 200.0,
                    key: None,
                    owner: None,
                    army,
                },
            );
            let got = people.take_casualties();
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].how, crate::npc::How::Shot);
            assert_eq!((got[0].by_her, got[0].killed), (!army, true));
        }
    }

    // Whose fire, collapse or moving prop it was is not kept, so such a
    // casualty is nobody's: the line says so and the cash stays, through to
    // the scripts' watch on the death, though her kills still hold them for
    // other watches as before. But where another's strike lit it, brought
    // it down or threw it, the hurt and the kill are not hers either.
    #[test]
    fn a_labelled_civilian_no_one_killed_costs_nothing() {
        use crate::npc::How;
        let ways = [How::Fire, How::Collapse, How::Prop];
        for (how, others) in ways.into_iter().flat_map(|h| [(h, false), (h, true)]) {
            let mut physics = crate::npc::tests::ground();
            let mut player = Player::new(60.0, 0.0, 0.0, None);
            let mut people = People::default();
            let post = crate::npc::Brain::Post { facing: 0.0 };
            let rig = crate::npc::tests::rig();
            let mut n = crate::npc::Npc::new(0, &rig, Vec3::ZERO, 0.0, post, Some(1));
            n.hp = 5.0;
            n.soldier = false;
            n.civ_label = Some(true);
            people.npcs.push(n);
            let mut combat = Combat::default();
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut Vec::new(),
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            match how {
                How::Fire => {
                    let fire = m2_engine::fire::FireTemplate {
                        ignitor: m2_engine::fire::Ignitor {
                            radius: 2.0,
                            least: 100.0,
                            most: 150.0,
                        },
                        life: Some((5.0, 0.0)),
                    };
                    let area = combat.ignitors.start(7, &fire, Vec3::Y, None, None, 0.5);
                    area.others = others;
                    combat.burn(&mut field, 0.5);
                }
                How::Collapse => {
                    let (lo, hi) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 4.0, 1.0));
                    combat.collapse_catches(
                        super::CollapseBox {
                            world: (lo, hi),
                            model: (Mat4::IDENTITY, lo, hi),
                            shape: None,
                        },
                        others,
                    );
                    combat.collapse_step(&mut field);
                }
                _ => {
                    let event = m2_engine::run_over::Event {
                        size: 1e5,
                        closing: 20.0,
                    };
                    let key = StaticKey::Entity(9);
                    combat.threw(vec![key], others);
                    let thrown = combat.thrown_by_others(key);
                    combat.bumped_person(field.people, 0, (event, 20.0), 0, Vec3::X, thrown);
                }
            }
            let n = &people.npcs[0];
            assert!(!n.alive, "{how:?}");
            assert_eq!(
                (n.hurt_by_her, n.killed_by_her),
                (!others, !others),
                "{how:?}"
            );
            let mut m = crate::mission::stand_in_faction_manager(&[1]);
            let hero = m.world().borrow().player.unwrap();
            let got = people.take_casualties();
            assert_eq!(got.len(), 1, "{how:?}");
            assert_eq!((got[0].how, got[0].by_her), (how, false));
            let line = crate::mission::tell_casualty(&m, &got[0]);
            assert!(line.contains("not hers; penalty 0"), "{line}");
            assert_eq!(people.her_kills().contains(&1), !others, "{how:?}");
            m.kill_by(1, hero);
            m.tick(0.1);
            assert_eq!(m.resources().0, 100_000.0, "{how:?}");
        }
    }

    /// The last *hurt* says whose an explosive is: a hit its damage row
    /// takes nothing of leaves that as it was, whoever's either is.
    #[test]
    fn a_hit_that_does_nothing_does_not_change_whose_a_drum_is() {
        for others in [true, false] {
            let mut e = Explosive {
                object: 0,
                entity: None,
                at: Vec3::ZERO,
                size: 1.0,
                hp: 50.0,
                gone: false,
                row: None,
                burn: None,
                burning: None,
                blast: None,
                damaged_at: None,
                damaged: false,
                by_another: false,
            };
            let mut combat = Combat {
                others_strike: others,
                ..Combat::default()
            };
            combat.wear_explosive(&mut e, 10.0);
            assert_eq!(e.by_another, others);
            combat.others_strike = !others;
            combat.wear_explosive(&mut e, 0.0);
            assert_eq!(e.by_another, others, "a hit of nothing");
            combat.wear_explosive(&mut e, 1.0);
            assert_eq!(e.by_another, !others, "a hurt");
        }
    }

    /// A vehicle another's strike hurt: the fire riding on it, the blast its
    /// wreck sets off and the vehicle that fire burns are none of hers, and
    /// a hit of hers that does nothing changes none of it. By her strike,
    /// all are.
    #[test]
    fn what_a_struck_vehicle_does_after_keeps_whose_strike_it_was() {
        use m2_assets::model::{Node, PartMachine, PartStates, STATE_INTACT, StateActs};
        use m2_engine::vehicle_damage::{DamageModel, PartDamage};
        const WRECKING: u32 = 0x51;
        const BLOWS: u32 = 0x52;
        const GO: u32 = 0x53;
        for others in [true, false] {
            // Its one part, sent `GO`, starts `BLOWS` where it stands.
            let machine = PartMachine {
                node: Some(0),
                states: vec![(STATE_INTACT, Vec::new()), (WRECKING, Vec::new())],
                starts: [Some(STATE_INTACT), None],
                acts: vec![
                    StateActs {
                        on: vec![(GO, WRECKING)],
                        ..Default::default()
                    },
                    StateActs {
                        emitters: vec![(BLOWS, Ok(0))],
                        ..Default::default()
                    },
                ],
            };
            let model = DamageModel {
                states: PartStates {
                    machines: vec![machine],
                    ..Default::default()
                },
                nodes: vec![Node::default()],
                rest: vec![Mat4::IDENTITY],
                boxes: vec![None],
            };
            let mut physics = crate::npc::tests::ground();
            let mut vehicles = Vec::new();
            for (x, entity) in [(0.0, 0x90), (6.0, 0x91)] {
                let mut spec = crate::npc::tests::tank(Default::default());
                spec.damage = Some(std::sync::Arc::new(model.clone()));
                let at = Vec3::new(x, 0.1, 0.0);
                let id = physics.add_vehicle(&spec, at, 0.0);
                vehicles.push(crate::traffic::tests::parked(spec, id, entity));
            }
            physics.step(1.0 / 60.0);
            let mut people = People::default();
            // One by the fire, one only the wreck's blast reaches.
            for at in [Vec3::new(3.0, 0.0, 0.0), Vec3::new(-12.0, 0.0, 0.0)] {
                let post = crate::npc::Brain::Post { facing: 0.0 };
                let rig = crate::npc::tests::rig();
                let mut n = crate::npc::Npc::new(0, &rig, at, 0.0, post, Some(1));
                n.hp = 1e4;
                people.npcs.push(n);
            }
            let mut player = Player::new(200.0, 0.0, 0.0, None);
            let mut field = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            };
            let mut combat = Combat::default();
            let small = Blast {
                radius: 1.0,
                damage: 10.0,
                min_damage: 10.0,
                ..test_blast()
            };
            let was = others.then(|| combat.by_another(&field));
            combat.explode_keyed(&mut field, Vec3::new(-2.0, 1.0, 0.0), Some(small), None);
            combat.hers_again(&mut field, was);
            let ids = [0, 1].map(|i| field.vehicles[i].id.unwrap());
            assert!(field.vehicles[0].damage > 0.0 && field.vehicles[1].damage == 0.0);
            let v = &mut field.vehicles[0];
            combat.hurt_vehicle(field.physics, v, 0, 0.0);
            assert_eq!(combat.struck_by_others.contains(&ids[0]), others);
            assert_eq!(combat.hurt_by_her.contains(&ids[0]), !others);

            // A fire riding on it, itself nobody's strike's.
            let fire = m2_engine::fire::FireTemplate {
                ignitor: m2_engine::fire::Ignitor {
                    radius: 4.0,
                    least: 10.0,
                    most: 50.0,
                },
                life: None,
            };
            let rides = Some((vehicle_owner(0), Vec3::new(3.0, 1.0, 0.0)));
            let at = Vec3::new(3.0, 1.0, 0.0);
            combat.ignitors.start(7, &fire, at, rides, None, 0.5);
            combat.burn(&mut field, 0.5);
            assert!(field.people.npcs[0].hp < 1e4, "burnt");
            assert_eq!(field.people.npcs[0].hurt_by_her, !others);
            assert!(field.vehicles[1].damage > 0.0, "burnt too");
            assert_eq!(combat.struck_by_others.contains(&ids[1]), others);
            assert_eq!(combat.hurt_by_her.contains(&ids[1]), !others);

            // Its part's state sets off a blast.
            let blast = Blast {
                radius: 20.0,
                min_damage: 20.0,
                ..test_blast()
            };
            combat.wreck_blasts.insert(BLOWS, vec![(Vec3::ZERO, blast)]);
            let mut parts = PartDamage::new(&model, &Default::default());
            parts.send(&model, 0, GO);
            field.vehicles[0].parts = Some(parts);
            assert_eq!(field.people.npcs[1].hp, 1e4);
            combat.part_blasts(&mut field);
            assert!(field.people.npcs[1].hp < 1e4, "the wreck's blast");
            assert_eq!(field.people.npcs[1].hurt_by_her, !others);
        }
    }

    #[test]
    fn a_crew_keeps_its_aim_point_five_seconds_unseen() {
        // Looked for every 0.2 s: it lets go once 5 s have gone by.
        let mut unseen = 0.0;
        let mut held = 0;
        while crew_holds(unseen + CREW_LOOK) {
            unseen += CREW_LOOK;
            held += 1;
        }
        // 24 or 25 looks held, by rounding: under 5 s, never past it.
        assert!((24..=25).contains(&held), "{held} {unseen}");
        assert!(unseen < CREW_LOST && unseen > CREW_LOST - CREW_LOOK - 1e-3);
    }

    // A crew that fights her holds its aim point for 5 s when she goes out
    // of its sight, but lets go at once when she passes for theirs (the 360
    // drops the target, 0x822E0D68), and goes for her again after. One a
    // script has ordered at her is not let off.
    #[test]
    fn a_crew_lets_go_of_her_at_once_as_she_passes_for_theirs() {
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut v = gunship(0.0);
        v.spec.kind = "car".into();
        v.spec.tuning.gun = None;
        v.spec.armed.remove(0);
        v.spec.armed[0].priority = 0;
        v.spec.armed[0].weapon.aim_ai = 15f32.to_radians();
        v.crew = vec![("seat_driver".into(), "VZ Soldier".into())];
        v.guid = Some(9);
        v.id = Some(physics.add_vehicle(&v.spec, Vec3::new(0.0, 0.1, 0.0), 0.0));
        physics.step(dt);
        let mut vehicles = vec![v];
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        let mut people = People::default();
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        let mut c = Combat::default();
        let arsenal = Arsenal::default();
        // Rounds fired in 4 s, less than a crew holds an aim point for, and
        // whether it has her as its foe after.
        let mut run = |c: &mut Combat, disguise: Option<&'static str>| {
            people.set_disguise(disguise);
            let mut rounds = 0;
            for _ in 0..240 {
                let mut f = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                c.crews_fire(&mut f, dt);
                rounds += c.projectiles().count();
                c.projectiles.clear();
            }
            (rounds > 0, !c.crews_on_her().is_empty())
        };
        assert_eq!(run(&mut c, None), (true, true));
        assert_eq!(run(&mut c, Some("Vza")), (false, false));
        assert_eq!(run(&mut c, None), (true, true));
        // Another army's disguise is none to them.
        assert_eq!(run(&mut c, Some("Chi")), (true, true));
        let order = crate::orders::Target {
            at: Vec3::new(0.0, 1.0, 60.0),
            who: crate::npc::HER,
            seat: None,
            driver: true,
            priority: 1.0,
        };
        c.ordered.insert(9, vec![order]);
        assert_eq!(run(&mut c, Some("Vza")), (true, true));
    }

    /// Whose gun [`mounted_spread`] has fire.
    #[derive(Clone, Copy, PartialEq)]
    enum Mounts {
        Crew,
        HerGunner,
        /// A pursuer's gunner, who leads her.
        Pursuer,
        Pilot,
    }

    /// The widest angle between any two of 20 s of rounds
    /// ([`mounted_rounds`]).
    fn mounted_spread(whose: Mounts, aims: (f32, f32), aim_ai: f32, yaw: f32) -> f32 {
        let (ways, _) = mounted_rounds(whose, aims, aim_ai, yaw, 1200);
        assert!(ways.len() > 3, "{} rounds", ways.len());
        (ways.iter())
            .flat_map(|a| ways.iter().map(|b| a.angle_between(*b)))
            .fold(0.0, f32::max)
    }

    /// The ways of the rounds that `whose` gun, which strays by nothing
    /// itself, sends in `frames` from 60 m at one who stands still, and
    /// where a pilot's or pursuer's wander is then. Its rider has `aims` for
    /// `Accuracy` and `Honorable`; she looks along `yaw`, the gun's way at 0.
    fn mounted_rounds(
        whose: Mounts,
        aims: (f32, f32),
        aim_ai: f32,
        yaw: f32,
        frames: usize,
    ) -> (Vec<Vec3>, AimWander) {
        let dt = 1.0 / 60.0;
        let mut physics = ground();
        let mut v = gunship(0.0);
        if whose != Mounts::Pilot {
            v.spec.kind = "car".into();
        }
        v.spec.tuning.gun = None;
        v.spec.armed.remove(0);
        v.spec.armed[0].priority = 0;
        v.spec.armed[0].weapon.aim_ai = aim_ai;
        v.crew = vec![("seat_driver".into(), "VZ Soldier".into())];
        if whose == Mounts::HerGunner {
            v.spec.armed[0].seat = m2_assets::name_hash("seat_gunner");
            v.crew.clear();
        }
        v.id = Some(physics.add_vehicle(&v.spec, Vec3::new(0.0, 0.1, 0.0), 0.0));
        physics.step(dt);
        let mut vehicles = vec![v];
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        let mut people = People::default();
        for _ in 0..3 {
            player.update(&physics, Default::default(), dt);
        }
        if whose == Mounts::HerGunner {
            player.driving = Some(0);
            let foe = Vec3::new(0.0, 0.0, 60.0);
            let post = Brain::Post { facing: 0.0 };
            let mut foe = Npc::new(0, &rig(), foe, 0.0, post, None);
            foe.faction = Some("Vza");
            people.npcs.push(foe);
            people.seat_gunner(7, aims);
        }
        let mut c = Combat {
            pilot_view: Some((
                player.character.position,
                Vec3::new(yaw.sin(), 0.0, yaw.cos()),
            )),
            rider_aims: [("vz soldier".to_string(), aims)].into_iter().collect(),
            ..Combat::default()
        };
        let arsenal = Arsenal::default();
        let mut ways: Vec<Vec3> = Vec::new();
        for _ in 0..frames {
            let mut f = Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            };
            match whose {
                Mounts::Crew => c.crews_fire(&mut f, dt),
                Mounts::HerGunner => c.gunners_fire(&mut f, dt),
                Mounts::Pursuer | Mounts::Pilot => {
                    c.pilot_shots = vec![crate::gunships::Shot {
                        vehicle: 0,
                        at: c.target(f.player, true).expect("she stands"),
                        dist: 60.0,
                        run: false,
                        seat: 0,
                        priority: 0,
                        lead: (whose == Mounts::Pursuer).then_some(crate::gunships::Lead {
                            velocity: Vec3::ZERO,
                            watched: Vec3::ZERO,
                            speed: 60.0,
                            gravity: 0.0,
                        }),
                    }];
                    c.pilots_fire(&mut f, dt);
                }
            }
            ways.extend(c.projectiles().map(|p| p.2));
            c.projectiles.clear();
        }
        let wander = c.pilot_guns.get(&(0, 0)).map(|g| g.wander);
        (ways, wander.unwrap_or_default())
    }

    // 0x822AE598: a helicopter's pilot has his aim wandered twice in a think
    // while he holds the trigger, a pursuer's gunner once.
    #[test]
    fn a_pilots_aim_wanders_twice_a_think_as_he_fires() {
        let after = |whose, frames| {
            let wide = 15f32.to_radians();
            let (_, w) = mounted_rounds(whose, (0.4, 0.8), wide, 0.0, frames);
            w.aim(Vec3::ZERO, Vec3::Z * 60.0) - Vec3::Z * 60.0
        };
        let (pilot, gunner) = (after(Mounts::Pilot, 4), after(Mounts::Pursuer, 8));
        assert!(pilot.length() > 1e-3, "{pilot}");
        assert!(pilot.distance(gunner) < 1e-5, "{pilot} {gunner}");
    }

    // 0x822C95D8: a gunner in a vehicle runs the soldiers' fire control, so
    // his aim wanders by his own `Accuracy` and `Honorable`; one with
    // neither fault has a goal of nothing to wander to.
    #[test]
    fn a_vehicle_gunners_aim_wanders_by_his_own_accuracy() {
        let wide = 15f32.to_radians();
        for whose in [
            Mounts::Crew,
            Mounts::HerGunner,
            Mounts::Pursuer,
            Mounts::Pilot,
        ] {
            let n = whose as u8;
            let sure = mounted_spread(whose, (1.0, 0.0), wide, std::f32::consts::PI);
            assert!(sure < 1e-3, "{n}: {sure}");
            let poor = mounted_spread(whose, (0.0, 0.0), wide, std::f32::consts::PI);
            assert!(poor > 5e-3, "{n}: {poor}");
        }
    }

    // 0x822BFAC0: `Honorable` widens it on her back, by her camera; the
    // round stays within its weapon's `MaxAimAngleAi` of the barrel
    // (0x82283A10), and one of 0 goes along it.
    #[test]
    fn a_vehicle_gunner_misses_her_back_wider_within_his_guns_angle() {
        let wide = 15f32.to_radians();
        for whose in [Mounts::Crew, Mounts::Pursuer, Mounts::Pilot] {
            let n = whose as u8;
            let face = mounted_spread(whose, (0.9, 0.8), wide, std::f32::consts::PI);
            let back = mounted_spread(whose, (0.9, 0.8), wide, 0.0);
            assert!(back > face * 2.0, "{n}: {face} {back}");
            let held = mounted_spread(whose, (0.9, 0.8), 0.02, 0.0);
            assert!(held > 5e-3 && held < 0.045, "{n}: {held} of {back}");
        }
    }

    // In a vehicle it is that they aim at, no person: `Honorable` counts
    // nothing then.
    #[test]
    fn her_back_counts_only_on_foot() {
        let mut physics = ground();
        let mut player = Player::new(0.0, 60.0, 0.0, None);
        for _ in 0..3 {
            player.update(&physics, Default::default(), 1.0 / 60.0);
        }
        let c = Combat {
            pilot_view: Some((Vec3::ZERO, Vec3::Z)),
            ..Combat::default()
        };
        let (mut people, mut vehicles) = (People::default(), Vec::new());
        let arsenal = Arsenal::default();
        let f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        assert!(c.her_back(&f, Vec3::Y).expect("on foot") > 0.99);
        assert!(c.her_back(&f, Vec3::Z * 120.0).expect("on foot") < -0.99);
        f.player.driving = Some(0);
        assert_eq!(c.her_back(&f, Vec3::Y), None);
    }

    #[test]
    fn gunners_fire_in_the_360s_cycle_by_distance_and_view() {
        // The assault rifle's hint: 0.8 s bursts both ends, pauses 1.5 s
        // at 1 m to 9 s at 70 m; 450 a minute.
        let hint = m2_engine::weapons::FireHint {
            min_range: 1.0,
            range: 70.0,
            angle: 2,
            on: 0.8,
            off: 9.0,
            on_close: 0.8,
            off_close: 1.5,
            against: [3, 1, 0, 0],
            kinds: [3, 1],
            single: false,
        };
        let gap = 60.0 / 450.0;
        // 20 s at 60 a second: the times each burst starts and the rounds.
        let run = |dist: f32, seen: bool| {
            let mut cycle = m2_engine::weapons::FireCycle::default();
            let (mut wait, mut rounds, mut starts) = (0.0f32, 0, Vec::new());
            let mut held = false;
            for n in 0..1200 {
                let dt = 1.0 / 60.0;
                cycle.tick(dt);
                wait -= dt;
                let pulls = gunner_pulls(&mut cycle, Some(&hint), dist, seen);
                if pulls && !held {
                    starts.push(n as f32 * dt);
                }
                held = pulls;
                if pulls && wait <= 0.0 {
                    rounds += 1;
                    wait = gap;
                }
            }
            (starts, rounds)
        };
        // 35.5 m, in view: t = 0.5, a 0.8 s burst and a 5.25 s pause.
        let (starts, rounds) = run(35.5, true);
        assert!((starts[1] - starts[0] - 6.05).abs() < 0.05, "{starts:?}");
        assert_eq!(starts.len(), 4);
        // Six or seven rounds a 0.8 s burst at 450 a minute, the same
        // every time (no jitter).
        assert!((24..=28).contains(&rounds), "{rounds}");
        // Out of her view the pause doubles: 0.8 + 10.5.
        let (starts, _) = run(35.5, false);
        assert!((starts[1] - starts[0] - 11.3).abs() < 0.05, "{starts:?}");
        // Close in, the close pause: at 1 m, 0.8 + 1.5.
        let (starts, _) = run(1.0, true);
        assert!((starts[1] - starts[0] - 2.3).abs() < 0.05, "{starts:?}");
        // No hint: 2 s and 2 s.
        let mut c = m2_engine::weapons::FireCycle::default();
        assert!(gunner_pulls(&mut c, None, 30.0, true));
        assert_eq!(c.cycle, 4.0);
    }

    #[test]
    fn a_gunners_pintle_turns_at_its_pace_and_stops_at_its_arc() {
        use m2_engine::seats::TurretRecord;
        // The M151's pintle: +-70 degrees at 100 a second.
        let aimer = m2_engine::vehicle::Aimer {
            record: TurretRecord {
                name: 1,
                bone_yaw: Some(2),
                bone_pitch: None,
                yaw: (-70f32.to_radians(), 70f32.to_radians()),
                yaw_speed: 100f32.to_radians(),
                pitch: (-0.3, 0.6),
                pitch_speed: 1.0,
            },
            yaw_nodes: Vec::new(),
            pitch_nodes: Vec::new(),
            yaw_pivot: None,
            pitch_pivot: None,
        };
        let dt = 1.0 / 60.0;
        // A foe 60 degrees off: inside its arc, so its gunner may fire at
        // once (0x822EF8C8), while the pintle takes 0.6 s to get there.
        let want = (60f32.to_radians(), 0.0);
        assert!(aimer.record.reaches(want, 0.0));
        let mut aim = (0.0, 0.0);
        let mut rate = 0.0;
        let mut t = 0.0;
        while (aim.0 - want.0).abs() > 1e-4 {
            aim = aimer.step(aim, &mut rate, want, dt);
            t += dt;
        }
        assert!((0.55..0.65).contains(&t), "{t}");
        // One behind, or too high: the gun stops at its arc and its gunner
        // never fires.
        let want = (170f32.to_radians(), 0.0);
        assert!(!aimer.record.reaches(want, 0.0));
        assert!(!aimer.record.reaches((0.0, 0.7), 0.0));
        for _ in 0..300 {
            aim = aimer.step(aim, &mut rate, want, dt);
        }
        assert!((aim.0 - 70f32.to_radians()).abs() < 1e-5);
    }

    // A bash press bashes unless she is in a bash: presses during one are
    // dropped, the next is taken the moment it ends, and nothing else
    // (her gun's cooling) holds it back (0x8222A828).
    #[test]
    fn a_bash_waits_only_for_the_last_bash() {
        assert!(takes_bash(true, true, false));
        assert!(!takes_bash(true, false, false), "in a bash: dropped");
        assert!(!takes_bash(true, true, true), "its blow still to land");
        assert!(!takes_bash(false, true, false));
        let mut physics = ground();
        let dt = 1.0 / 60.0;
        let mut player = Player::new(0.0, 0.0, 0.0, None);
        let mut people = People::default();
        people.npcs.push(Npc::new(
            0,
            &rig(),
            Vec3::new(0.0, 1.0, 1.0),
            std::f32::consts::PI,
            Brain::Post { facing: 0.0 },
            Some(1),
        ));
        for _ in 0..3 {
            people.update(&mut physics, &[], Vec3::ZERO, None, dt);
            player.update(&physics, Default::default(), dt);
        }
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        // Her rifle still cooling from a shot: the bash goes at once (it
        // waited for the old 0.8 s gap's shared cooldown before).
        let mut combat = Combat {
            reload: 0.5,
            ..Combat::default()
        };
        let bash = Trigger {
            melee: true,
            ..Trigger::default()
        };
        let mut field = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.step(&mut field, bash, dt);
        assert_eq!(combat.hits, 1);
        // Without her bash clip it is over as it lands: the next press,
        // one step later, bashes again.
        assert!(field.player.can_bash());
        assert!(combat.bash_in.is_none());
    }

    /// Staggering from a blast she uses no weapon: held down all through
    /// it, fire, the bash and the grenade do nothing, and the reload it
    /// cut short is not done. The stagger stays on her body. After it the
    /// bash goes again.
    #[test]
    fn staggering_from_a_blast_she_uses_no_weapon() {
        let (mut physics, mut player) = crate::player::tests::stagger_scene();
        player.clips.bash = Some((3, 0.1));
        let mut people = People::default();
        let arsenal = Arsenal::default();
        let mut vehicles = Vec::new();
        let mut combat = Combat {
            changing: Some(0.5),
            ..Combat::default()
        };
        combat.rifle_rounds.clip = 5;
        let (clip, left) = (combat.rifle_rounds.clip, combat.grenades);
        let dt = 1.0 / 60.0;
        let all = Trigger {
            fire: true,
            throw: true,
            throw_held: true,
            melee: true,
            ..Trigger::default()
        };
        assert!(player.stagger(&crate::player::tests::blast(Vec3::Z), false));
        let mut steps = 0;
        loop {
            combat.step(
                &mut Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                },
                all,
                dt,
            );
            assert!(player.bashing.is_none() && player.grabbing.is_none());
            assert!(player.throwing.is_none() && combat.changing.is_none());
            assert_eq!((combat.rifle_rounds.clip, combat.grenades), (clip, left));
            player.update(&physics, Default::default(), dt);
            if player.driven.is_none() {
                break;
            }
            steps += 1;
            let rig = &player.model.as_ref().unwrap().1;
            assert_eq!(rig.animator.current().map(|c| c.0), Some(5));
            assert_eq!(rig.animator.upper(), None);
        }
        assert!(steps > 55, "{steps}");
        let melee = Trigger {
            melee: true,
            ..Trigger::default()
        };
        combat.step(
            &mut Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut people,
                vehicles: &mut vehicles,
                arsenal: &arsenal,
                explosives: &mut [],
            },
            melee,
            dt,
        );
        assert!(player.bashing.is_some(), "free again");
    }

    /// Taking up or putting down someone she carries, her weapons and a
    /// reload under way are as they were: only a blast's stagger holds
    /// them back.
    #[test]
    fn a_carrys_clip_leaves_her_weapons_to_her() {
        let (mut physics, mut player) = crate::player::tests::stagger_scene();
        player.clips.bash = Some((3, 0.1));
        assert!(player.start_driven(Some(3), false));
        let mut combat = Combat {
            changing: Some(0.5),
            ..Combat::default()
        };
        let melee = Trigger {
            melee: true,
            ..Trigger::default()
        };
        combat.step(
            &mut Field {
                physics: &mut physics,
                player: &mut player,
                people: &mut People::default(),
                vehicles: &mut Vec::new(),
                arsenal: &Arsenal::default(),
                explosives: &mut [],
            },
            melee,
            1.0 / 60.0,
        );
        assert!(combat.changing.is_some(), "the reload goes on");
        assert!(player.bashing.is_some(), "she bashes");
    }

    #[test]
    fn with_her_weapons_away_she_may_still_set_off_c4_and_call_support() {
        let all = Trigger {
            fire: true,
            reload: true,
            aim: true,
            throw: true,
            throw_held: true,
            melee: true,
            select: Some(Weapon::Rifle),
            next_explosive: true,
            detonate: true,
            seat: true,
            support: true,
            support_down: true,
            pda: true,
        };
        assert_eq!(
            all.weapons_away(),
            Trigger {
                detonate: true,
                support: true,
                support_down: true,
                pda: true,
                ..Trigger::default()
            }
        );
    }

    // Her C4 out in the world is what the scripts are told of (`C4`
    // blinks and beeps it); her mines are not.
    #[test]
    fn only_her_c4_lying_out_is_listed_for_the_scripts() {
        let mut combat = Combat::default();
        let charge = |id, mine| Projectile::Charge {
            id,
            ammo: 0x8000_5fd4,
            at: Vec3::new(id as f32, 0.0, 0.0),
            velocity: Vec3::ZERO,
            model: None,
            stuck: true,
            blast: None,
            timer: f32::INFINITY,
            mine,
            fall: 0.0,
        };
        let mine = Mine {
            arm: 1.0,
            reach: 2.0,
            life: 10.0,
            blast: None,
            planted: 0x8000_6b6c,
        };
        combat.projectiles.push(charge(1, None));
        combat.projectiles.push(charge(2, Some(mine)));
        combat.projectiles.push(charge(3, None));
        let lying: Vec<_> = combat.charges_lying().collect();
        assert_eq!(
            lying,
            [
                (1, 0x8000_5fd4, Vec3::new(1.0, 0.0, 0.0)),
                (3, 0x8000_5fd4, Vec3::new(3.0, 0.0, 0.0))
            ]
        );
    }

    // An armed mine is listed as the template it has become; one still
    // arming is not; a mine its script removed is gone.
    #[test]
    fn armed_mines_are_listed_as_planted_and_can_be_removed() {
        let mut combat = Combat::default();
        let mine = |id, timer| Projectile::Charge {
            id,
            ammo: 0x8000_6ea1,
            at: Vec3::new(id as f32, 0.0, 0.0),
            velocity: Vec3::ZERO,
            model: None,
            stuck: true,
            blast: None,
            timer,
            mine: Some(Mine {
                arm: 6.0,
                reach: 3.0,
                life: f32::INFINITY,
                blast: None,
                planted: 0x8000_6b6c,
            }),
            fall: 0.0,
        };
        combat.projectiles.push(mine(1, -0.5));
        combat.projectiles.push(mine(2, 4.0));
        let planted: Vec<_> = combat.mines_planted().collect();
        assert_eq!(planted, [(1, 0x8000_6b6c, Vec3::new(1.0, 0.0, 0.0))]);
        combat.remove_charge(1);
        assert_eq!(combat.mines_planted().count(), 0);
        assert_eq!(combat.projectiles.len(), 1);
    }

    #[test]
    fn what_a_state_started_is_heard_as_its_template() {
        let mut combat = Combat::default();
        let at = Vec3::new(1.0, 2.0, 3.0);
        combat.created(vec![(0x8000_1234, at)]);
        assert_eq!(
            combat.take_sounds(),
            vec![Sound::Created {
                at,
                template: 0x8000_1234
            }]
        );
    }

    #[test]
    fn a_pickup_taken_is_heard_as_its_template() {
        let mut combat = Combat::default();
        let at = Vec3::new(4.0, 0.0, 2.0);
        combat.taken(at, 0x8000_a286);
        assert_eq!(
            combat.take_sounds(),
            vec![Sound::Taken {
                at,
                template: 0x8000_a286
            }]
        );
    }

    // Soldiers rate her by her own guns' `WeaponHint`s, the launcher's
    // only while she carries one (0x822EC1B8 walks her items).
    #[test]
    fn her_threat_comes_from_the_guns_she_carries() {
        use m2_engine::ai_target::{HUMAN, threat};
        let hint = |range: f32, against: [u32; 4]| m2_engine::weapons::FireHint {
            min_range: 1.0,
            range,
            angle: 2,
            on: 0.8,
            off: 1.0,
            on_close: 0.8,
            off_close: 1.0,
            against,
            kinds: [3, 1],
            single: false,
        };
        let mut combat = Combat::default();
        combat.rifle.hint = Some(hint(50.0, [3, 1, 0, 0]));
        combat.launcher.hint = Some(hint(150.0, [1, 3, 0, 0]));
        combat.second = None;
        let rate = |c: &Combat, d: f32| threat(c.carried_hints().iter().flatten(), HUMAN, d, false);
        assert!(rate(&combat, 30.0) > 0.0, "her rifle in its range");
        assert_eq!(rate(&combat, 100.0), 0.0, "beyond it, and no launcher");
        combat.second = Some(Weapon::GrenadeLauncher);
        assert!(rate(&combat, 100.0) > 0.0, "the launcher reaches");
        combat.rifle.hint = None;
        assert_eq!(
            rate(&combat, 30.0),
            rate(&combat, 100.0),
            "a gun with no hint adds nothing"
        );
    }
}

/// What her reload's gates read ([`reload_held_back`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct ReloadGates {
    pub landed: bool,
    pub driving: bool,
    pub down: bool,
    pub holstered: bool,
    pub designator: bool,
    pub cooling: bool,
    pub throwing: bool,
    pub bashing: bool,
}

/// The first gate that keeps an empty clip from being changed
/// ([`Combat::change_clip`]'s, 0x82284FA0's): none when all are open.
pub fn reload_held_back(g: ReloadGates) -> Option<&'static str> {
    [
        (!g.landed, "not landed"),
        (g.driving, "in a vehicle"),
        (g.down, "down"),
        (g.holstered, "weapons away"),
        (g.designator, "a designator in her hands"),
        (g.cooling, "the gun's timer still running"),
        (g.throwing, "a throw under way"),
        (g.bashing, "a blow under way"),
    ]
    .into_iter()
    .find_map(|(held, why)| held.then_some(why))
}

#[cfg(test)]
mod reload_held_back_tests {
    use super::{ReloadGates, reload_held_back};

    #[test]
    fn the_first_closed_gate_is_named() {
        let open = ReloadGates {
            landed: true,
            ..ReloadGates::default()
        };
        assert_eq!(reload_held_back(open), None);
        let both = ReloadGates {
            designator: true,
            bashing: true,
            ..open
        };
        assert_eq!(reload_held_back(both), Some("a designator in her hands"));
        assert_eq!(reload_held_back(ReloadGates::default()), Some("not landed"));
    }
}
