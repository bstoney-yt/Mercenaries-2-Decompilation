//! What the template database says of every weapon: the guns people
//! carry, what they throw, and what vehicles mount (survey `arsenal`,
//! PC round r01 of the weapons thread: 283 weapon templates).
//!
//! A gun's template has a `WeaponProjectileBase`: its `FireType` (0 for
//! guns that fire while the trigger is held, 1 for one shot a pull: the
//! pistols, the shotgun, sniper rifles and every launcher), `RateOfFire`
//! (a minute), `iClipSize`, `MaxAmmoReserve` (clips), `iBulletsPerShot`
//! (the shotgun's 10), `iRoundsPerReload` (the shotgun's 1: it loads a
//! shell at a time) and its `AmmoTemplate`. The ammunition's
//! `ControllerVelocity` gives its `Velocity` and `HumanBoost` (the
//! velocity's multiple when a person fires it: a rifle round's 8, a
//! rocket's 2), its `ProjectilePhysics` its `Damage`, `DamageMinimum` and
//! `GravityScale`, its `DamageKey` the kind of damage (the damage table's
//! column), and its `SpawnOnDeath` (else its `TimerResponse`) the
//! explosion it becomes, whose `Explosive` gives `Radius`, `Damage`,
//! `MinDamage` and `MaxForce`.
//!
//! A thrown weapon (`Grenade`, `C4`, `Proximity Mine`) has a
//! `WeaponThrown` instead: its projectile, how many she carries, the
//! throw's speed at three reticle pitches (`ReticlePitchMin`/`Middle`/
//! max: -45, 0 and 45 degrees for the grenade, 9, 13 and 16 m/s),
//! `ThrowAngle`, whether it can be cooked (`bCook`) and the detonator it
//! needs (`TriggerTemplate`: C4's `C4 Detonator`).
//!
//! A vehicle's `PhysicalLink`s mount weapon templates at hardpoints under
//! link names; each seat's template has a `ControllerWeapon` per weapon
//! its rider fires (the link name, and its `Priority`: 0 the first), and
//! the vehicle's `WeaponCoupling`s chain link names that fire in turn (a
//! helicopter's rocket pods, one hardpoint after the next) or together (a
//! pair of machine guns), by their `Type` ([`Coupling`]).

use std::collections::HashMap;

use m2_assets::{Layer, name_hash};
use m2_math::glam::Vec3;

use crate::tuning::Table;

/// `PhysicalLink`'s field naming the template it links (name unknown).
const LINK: u32 = 0x5470_4554;
/// `ControllerVelocity`'s multiple of `Velocity` when a person fires it.
pub(crate) const HUMAN_BOOST: u32 = 0xf3f6_f0a9;
/// `ProjectilePhysics`' `DamageMinimum`, `DamageDropoffStart` and
/// `DamageDropoffStop` (metres: the carbine round's 15 and 50 m, the
/// shotgun's 5 and 50, the heavy machine gun's 20 and 300) and
/// `DamageDropoff` (names found by hashing, gap-list sweep; before, read
/// by their values alone). See [`Ammo::damage_at`].
const DAMAGE_MINIMUM: u32 = 0x33f1_fb12;
const DAMAGE_DROPOFF: u32 = 0xd698_8c68;
/// `ProjectilePhysics`' `HeroMultiplier` (name found by hashing guesses,
/// round 19): the carbine's, rifles', pistols' and machine guns' rounds 3,
/// the automatic rifle's and light machine gun's 2, the RPG's 1.5, the
/// sniper and anti-material rifles' and every bomb's 1.
const HERO_MULTIPLIER: u32 = 0x0858_81b0;
const FALLOFF_NEAR: u32 = 0xe184_b8a0;
const FALLOFF_FAR: u32 = 0x1d98_7340;
/// `SpawnOnDeath`'s and `TimerResponse`'s template field (name unknown).
const SPAWNS: u32 = 0x7461_c0cd;
/// `Equipment`'s carry class (`Rifle`, `Pistol`, `Rocket`, `Grenade`).
const CLASS: u32 = 0xd641_1a49;
/// `Equipment`'s own name for its clips (@8, the field's name not
/// recovered): what the 360's query fills the on-foot table's
/// `PrimaryEquipmentName` with (828011C0).
const CLIP_NAME: u32 = 0xf287_50ba;
/// `HomingProjectile`'s turn rate (degrees a second) and the widest angle
/// off its nose it keeps a target in (degrees).
const TURN_SPEED: u32 = 0xcefb_c415;
const MAX_ANGLE: u32 = 0xa10e_79fa;
/// `HomingProjectile`'s third field (@8, name unknown): the radius within
/// which the missile bursts on nearing its goal (360 0x82293280 compares
/// its square with the distance's; the Vehicle AT Missile's 0.5, the
/// Grapple Hook's 1, the rest 0).
const PROXIMITY: u32 = 0xda65_39b3;
/// `HomingWeapon`'s lock cone, degrees (its name not found; the 360's
/// weapon-equipped event sizes the lock-on frame by it, `0x8234F458`).
const LOCK_CONE: u32 = 0x6749_c828;
/// `HomingWeapon`'s lock range, metres (the Stinger's 400): the cone
/// test's range (360 0x822938C0, record +0xc).
const LOCK_RANGE: u32 = 0x1a09_69d2;
/// `HomingWeapon`'s kind (+0: 1 ground, 2 air, 3 the TOW's, 4 the
/// grapple's), least target signature (+4) and cone half-angle (+8,
/// degrees), as 0x822938C0 and 0x82294318 read them (names unknown).
const SEEK_KIND: u32 = 0x28e1_0525;
const SEEK_SIGNATURE: u32 = 0x8b2b_83f1;
const SEEK_CONE: u32 = LOCK_CONE;
/// `HomingTarget`'s ground and air signatures (+0, +4; the runtime
/// component's +0x24 / +0x28 that 0x822938C0 picks by the weapon's kind:
/// a CRX's 1 and 0, a helicopter's 0 and 1). Names unknown.
const SIGNATURE_GROUND: u32 = 0xe49a_d93b;
const SIGNATURE_AIR: u32 = 0x4d93_dc23;
/// `WeaponThrown`'s throw speeds at the reticle's lowest, middle and
/// highest pitch (unnamed: the grenade's 9, 13 and 16 m/s; inferred from
/// `ReticlePitchMin`/`Middle` beside them), and the throw's rise.
const THROW_SPEEDS: [u32; 3] = [0xd4c5_2205, 0x2666_7136, 0x6cef_3429];
const RETICLE_PITCHES: [u32; 3] = [0x0c14_ca3d, 0x7349_6c4c, 0xee87_3859];
/// `Pickup`'s refill template and amount (names unknown).
const PICKUP_REFILL: u32 = 0xc867_d0d0;
const PICKUP_AMOUNT: u32 = 0xa06b_3faa;
/// `ControllerWeapon`'s link name (name unknown).
const SEAT_WEAPON: u32 = 0x31e1_a9b0;
/// `WeaponCoupling`'s link names: a weapon's, then the next one's.
const COUPLE_FROM: u32 = 0x96a0_4514;
const COUPLE_TO: u32 = 0xadfb_c57f;
/// `Stimulus`' first field: a planted mine's reach, metres (the planted
/// proximity mine's 3; inferred).
const STIMULUS_REACH: u32 = 0x1417_f4dd;
/// `WeaponScatter`'s first field (see [`WeaponSpec::scatter`]).
const SCATTER: u32 = 0x0006_5d26;

/// `WeaponEffects`' `ShellEjectHardpoint` (the gun model's node a spent
/// case flies from, a name hash: `hp_shelleject` on all guns but the
/// covert pistol's `7eabfa05`; round 17 read its bits as a float, 0.035,
/// and took it for the flash's time) and `ShellEjectTemplate` (the case's effect,
/// `global_particle_shellsmall`). Both names found by hashing guesses.
const SHELL_HARDPOINT: u32 = 0xd62d_ab7b;
const SHELL: u32 = 0x1efe_cdea;
/// `SoundEffect`'s field naming a sound bank (the carbine's
/// `wpn_combatrifle` block's bank `50333181`; vehicles' engines too).
const SOUND_BANK: u32 = 0x14a6_7fa6;

/// What firing a gun looks and sounds like, as its template says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Feel {
    /// Its shots' sound bank (`SoundEffect`), a name hash: each gun
    /// family has its own (`wpn_combatrifle`, `wpn_shotgun`, ...).
    pub sound_bank: Option<u32>,
    /// Its `SoundSet` (a hash; the carbine's `01b47c45`): what the
    /// `Sounds` table keys its cues by ([`crate::gun_sounds`]).
    pub sound_set: Option<u32>,
    /// Its muzzle flash's template (`MuzzleFlashTemplate`:
    /// `global_particle_muzzleflash_blue` for the carbine).
    pub flash: Option<u32>,
    /// The model node the flash is spawned at, place and turn
    /// (`MuzzleFlashHardpoint`, a name hash).
    pub flash_hardpoint: Option<u32>,
    /// That template's own `Explosive`, if it has one: the 360 spawns the
    /// flash as an object at the muzzle (Gun_ShotLoop 0x82283A10, flag
    /// 0x40, through 0x82409B38), so it goes off as a blast, in its `Arc`
    /// about the muzzle's facing. From samples: the tank guns', the
    /// artillery's, the recoilless rifle's and a ship gun's.
    pub flash_blast: Option<Blast>,
    /// The effect of a spent case thrown out (`ShellEjectTemplate`:
    /// `global_particle_shellsmall`), and the model node it flies from
    /// (`ShellEjectHardpoint`, see [`SHELL_HARDPOINT`]).
    pub shell: Option<u32>,
    pub shell_hardpoint: Option<u32>,
    /// `WeaponScatter`'s seven fields in their order (see
    /// [`SCATTER_FIELDS`]; [`Feel::scatter_min`] and the next two are
    /// named, the first four are not).
    pub scatter: [f32; 7],
}

impl Feel {
    /// `ScatterMin`, `ScatterMax` and `ScatterPerShot`: the cone a gun's
    /// rounds leave in (degrees across, as the alpha reads them: the
    /// carbine's 1 to 2, the assault rifle's 1.5 to 3, the sniper rifle's 0
    /// to 3), and what each shot adds to it (0.2; the sniper rifle's 1).
    pub fn scatter_min(&self) -> f32 {
        self.scatter[4]
    }

    pub fn scatter_max(&self) -> f32 {
        self.scatter[5]
    }

    pub fn scatter_per_shot(&self) -> f32 {
        self.scatter[6]
    }

    /// `CenterBias` (`WeaponScatter`'s second field): how the rounds draw
    /// in on the aim ([`stray_360`]).
    pub fn center_bias(&self) -> f32 {
        self.scatter[1]
    }

    /// `ScatterAimModeMin` and `ScatterAimModeMax`: the cone's bounds
    /// while she aims (the carbine's 1 to 1.5 beside 1 to 2).
    pub fn aim_min(&self) -> f32 {
        self.scatter[2]
    }

    pub fn aim_max(&self) -> f32 {
        self.scatter[3]
    }

    /// The cone its next round leaves in, degrees, when its shots so far
    /// have taken it `bloom` past `ScatterMin` ([`Bloom::added`]). From the
    /// 360 code: the gun keeps the cone itself (its record's +0x48), set to
    /// `ScatterMin` as it is built (0x823F8D90) and held in its bounds each
    /// frame ([`Bloom::settle`]).
    pub fn cone(&self, bloom: f32) -> f32 {
        self.scatter_min() + bloom
    }
}

/// The way a round of her gun goes for an aim along unit `aim` out of its
/// cone `cone` degrees ([`Feel::cone`]) and `CenterBias` `bias`, given two
/// uniform picks `a` and `b` in [-0.5, 0.5). From the 360 code (0x822838B0,
/// each round): it tilts off the aim by `pow(u, bias + 1)` of the cone,
/// the whole cone (degrees, not half of it), `u` the first pick in 0..1,
/// and turns about the aim by the second times a full turn. A bias of 0
/// spreads its rounds evenly over the angle out (more near the aim than
/// over the area); the default 1 draws them in harder.
pub fn stray_360(aim: Vec3, cone: f32, bias: f32, a: f32, b: f32) -> Vec3 {
    let u = (a + 0.5).clamp(0.0, 1.0);
    let tilt = u.powf(bias + 1.0) * cone.max(0.0).to_radians();
    if tilt <= 0.0 {
        return aim;
    }
    let side = aim.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = side.cross(aim).normalize_or(Vec3::Y);
    let turn = (b + 0.5) * std::f32::consts::TAU;
    let off = (side * turn.cos() + up * turn.sin()) * tilt.sin();
    (aim * tilt.cos() + off).normalize_or(aim)
}

/// The way a round goes for an aim along unit `aim` out of a cone `cone`
/// degrees across, given two uniform picks `a` and `b` in [-0.5, 0.5):
/// anywhere in the round cone, evenly over its area. For the guns not
/// hers (soldiers', vehicles'); hers stray as the 360's do ([`stray_360`]).
///
/// Provenance: that the cone is round and its rounds spread evenly over
/// it is invented (the 360 code that strays a round was not read). Before
/// playtest 8 the alpha took each round sideways and up on their own, in
/// a square as wide as the cone, whose corners reach 1.41 times as far
/// out, so more rounds went wide of a soldier at range (`playerspread`
/// example, the carbine at rest at 100 m: 31% of rounds on him, 40%
/// now; her 56 guns' mean at 100 m: 19% to 25%).
pub fn stray_in_cone(aim: Vec3, cone: f32, a: f32, b: f32) -> Vec3 {
    let radius = 0.5 * cone.max(0.0).to_radians();
    if radius <= 0.0 {
        return aim;
    }
    let side = aim.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = side.cross(aim).normalize_or(Vec3::Y);
    let r = radius * (a + 0.5).clamp(0.0, 1.0).sqrt();
    let turn = (b + 0.5) * std::f32::consts::TAU;
    (aim + side * (r * turn.cos()) + up * (r * turn.sin())).normalize_or(aim)
}

/// What a gun's shots have taken its cone past `ScatterMin` ([`Feel::cone`]).
///
/// From the 360 code: each round adds `ScatterPerShot` as it goes
/// (0x822838B0, so a shotgun's ten add ten); every frame (0x8227F7A8) the
/// cone falls by `ScatterPerShot` over the gun's gap between rounds
/// (`60 / RateOfFire`, its record's +0x3C) times [`Bloom::SETTLE_HELD`]
/// a second with the trigger held, else [`Bloom::SETTLE_FREE`], and is
/// held between `ScatterMin` and `ScatterMax`, or `ScatterAimModeMin`
/// and `ScatterAimModeMax` while she aims. There is no rest before it
/// settles.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bloom {
    /// Degrees past `ScatterMin` (below it while aiming narrows it).
    pub added: f32,
}

impl Bloom {
    /// The settle's multiplier with the trigger held and without
    /// (0x8227F7A8: 0x820D9EDC and 0x820C77A4).
    pub const SETTLE_HELD: f32 = 0.5;
    pub const SETTLE_FREE: f32 = 2.0;

    /// After a round of a gun that feels as `feel`.
    pub fn shot(&mut self, feel: &Feel) {
        self.added += feel.scatter_per_shot().max(0.0);
    }

    /// After `dt` seconds of a gun `gap` seconds between rounds, its
    /// trigger `held` or not, her `aiming` or not.
    pub fn settle(&mut self, feel: &Feel, dt: f32, gap: f32, held: bool, aiming: bool) {
        let mut cone = feel.cone(self.added);
        if gap > 1e-4 {
            let rate = if held {
                Self::SETTLE_HELD
            } else {
                Self::SETTLE_FREE
            };
            cone -= feel.scatter_per_shot() / gap * rate * dt;
        }
        let (lo, hi) = if aiming {
            (feel.aim_min(), feel.aim_max())
        } else {
            (feel.scatter_min(), feel.scatter_max())
        };
        let cone = cone.min(hi).max(lo);
        self.added = cone - feel.scatter_min();
    }
}

/// `WeaponScatter`'s fields in the order the template database lists
/// them. The last three are `ScatterMin`, `ScatterMax` and
/// `ScatterPerShot` (names found by hashing guesses, round 19); the first
/// is `LowSkillScatter` (gap round 13: a soldier's cone, not a settle
/// rate); the second to fourth are not named. The third and fourth look like a second pair of a
/// least and a most (the third is never above the fourth, and both are
/// mostly below `ScatterMin` and `ScatterMax`: the carbine's 1 and 1.5
/// beside 1 and 2), perhaps for aiming or crouching; not decided.
pub const SCATTER_FIELDS: [u32; 7] = [
    0x0006_5d26,
    0xa2f3_cad9,
    0x3a4e_af3b,
    0x0bbd_cc45,
    0x2de4_f3c3,
    0x2f0e_093d,
    0x9318_44be,
];

/// The hand guns' sound banks, by name: each is its own block
/// (`wpn_combatrifle_P000_Q3.block`), and a gun template's `SoundEffect`
/// names one by hash (the carbine's `50333181`, `wpn_combatrifle`).
pub const GUN_BANKS: [&str; 26] = [
    "wpn_antiair",
    "wpn_antimaterialrifle",
    "wpn_assaultrifle",
    "wpn_automaticrifle",
    "wpn_bullpuprifle",
    "wpn_coilgun",
    "wpn_combatrifle",
    "wpn_covertpistol",
    "wpn_covertsmg",
    "wpn_designator_flare",
    "wpn_emplacedheavymg",
    "wpn_emplacedlightmg",
    "wpn_grapplegun",
    "wpn_grenadelauncher",
    "wpn_heavyatmissile",
    "wpn_huntingpistol",
    "wpn_lightmg",
    "wpn_machinepistol",
    "wpn_minigun",
    "wpn_pistol",
    "wpn_rocketlauncher",
    "wpn_rpg",
    "wpn_shotgun",
    "wpn_smg",
    "wpn_sniperrifle",
    "wpn_tankgun",
];
/// An explosion: `Explosive` and the explosion template's `DamageKey`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blast {
    /// Its template id (`Explosion (Grenade)`).
    pub template: u32,
    /// How far it reaches, metres, its damage at its heart and at its
    /// edge, and the push at its heart.
    pub radius: f32,
    pub damage: f32,
    pub min_damage: f32,
    pub max_force: f32,
    /// Its `DamageKey` (`Explosion`, `ExplosionLarge`).
    pub key: Option<u32>,
    /// Its `Explosive` `Detail`: how many rays it casts at a person before
    /// hurting them ([`crate::blast_cover::mode`]); 0 when not read.
    pub detail: u32,
    /// Its `Explosive` `Arc`, degrees: above 0, it reaches only what lies
    /// within half that of its facing ([`crate::blast_cover::in_arc`]); 0
    /// all round.
    pub arc: f32,
    /// The two blasts it joins, its own first, when its explosion has an
    /// `Explosive` of its own and links one more. The original sets each
    /// off for itself (inferred from the wreck's two blasts, measured in
    /// Xenia); here only the player takes them apart.
    pub parts: Option<[BlastPart; 2]>,
}

/// One of the two blasts a [`Blast`] joins ([`Blast::parts`]): the same
/// fields, as its own template has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlastPart {
    pub template: u32,
    pub radius: f32,
    pub damage: f32,
    pub min_damage: f32,
    pub key: Option<u32>,
    pub detail: u32,
}

impl Blast {
    /// Its damage `distance` metres from its heart: `damage` falling off
    /// to none at its edge, but never under `min_damage`; none past it
    /// ([`crate::durability::blast_damage`], from the 360 code).
    pub fn damage_at(&self, distance: f32) -> f32 {
        crate::durability::blast_damage(self.damage, self.min_damage, self.radius, distance)
    }

    /// This blast alone, as a part of one that joins it.
    fn part(&self) -> BlastPart {
        BlastPart {
            template: self.template,
            radius: self.radius,
            damage: self.damage,
            min_damage: self.min_damage,
            key: self.key,
            detail: self.detail,
        }
    }

    /// The blasts the player takes: each of the two it joins
    /// ([`parts`](Self::parts)), else itself.
    pub fn apart(&self) -> Vec<BlastPart> {
        self.parts
            .map_or_else(|| vec![self.part()], |parts| parts.to_vec())
    }

    /// Explosion `template`, whose `DamageKey` is `key`, as one blast of
    /// its own `Explosive` and those it links: the widest reach and hardest
    /// heart of them, of its own kind.
    fn joined(
        template: u32,
        key: Option<u32>,
        own: Option<Self>,
        linked: impl Iterator<Item = Self>,
    ) -> Option<Self> {
        let linked: Vec<Self> = linked.collect();
        let parts = match (own, linked.as_slice()) {
            (Some(own), [one]) => Some([own.part(), one.part()]),
            _ => None,
        };
        let all: Vec<Self> = own.into_iter().chain(linked).collect();
        let widest = all
            .iter()
            .copied()
            .max_by(|a, b| a.radius.total_cmp(&b.radius))?;
        Some(Self {
            template,
            damage: all.iter().map(|b| b.damage).fold(widest.damage, f32::max),
            key: key.or(widest.key),
            parts,
            ..widest
        })
    }
}

/// What a weapon fires.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ammo {
    pub template: u32,
    /// Its `Velocity` and `MaxVelocity`, m/s, and `HumanBoost`.
    pub velocity: f32,
    pub max_velocity: f32,
    pub human_boost: f32,
    /// `GravityScale`: 0 flies straight, 1 falls as anything does.
    pub gravity: f32,
    /// `Damage`, and `DamageMinimum`; `falloff` is `DamageDropoffStart`
    /// (metres flown before it falls) and `DamageDropoffStop` (the most
    /// metres it falls over).
    pub damage: f32,
    pub damage_min: f32,
    pub falloff: (f32, f32),
    /// `DamageDropoff`: the damage lost per metre past the start (the
    /// carbine round's 0.1, the shotgun's 0.5, the tank shells' 1; 0 on
    /// the sniper and anti-material rifles' rounds and every rocket).
    pub dropoff: f32,
    /// `HeroMultiplier`: what the hero's rounds of it do, times `Damage`
    /// (1 where the template gives none).
    pub hero: f32,
    pub key: Option<u32>,
    /// What it becomes where it strikes (`SpawnOnDeath`).
    pub blast: Option<Blast>,
    /// Seconds until its timer goes (`TriggerOnTimer`), what it then
    /// becomes (`TimerResponse`), if anything, and that template's blast
    /// if it is an explosion (a grenade's, C4's).
    pub timer: Option<(f32, Option<u32>)>,
    pub timer_blast: Option<Blast>,
    /// A homing round's `HomingProjectile`: turn rate (degrees a second),
    /// widest angle (degrees) and the proximity radius it bursts within
    /// of its goal (metres; 0 for none). Read by 0x82293660 into the
    /// missile's record +0x20, +0x28, +0x24.
    pub homing: Option<(f32, f32, f32)>,
    /// Its model, if it has one of its own.
    pub model: Option<u32>,
    /// It sticks where it lands (`Sticky`).
    pub sticky: bool,
    /// Its round's `FlightNoise` ([`crate::ordnance::FlightNoise`]).
    pub noise: Option<crate::ordnance::FlightNoise>,
}

/// How fast a round leaves a gun, m/s: its `Velocity`, times its
/// `HumanBoost` (at least 1) when the gun is the player's, with no
/// `MaxVelocity` cap. From the 360 code: `Projectile_Launch` 0x82298208
/// takes the `ControllerVelocity` record's +8, and multiplies it by +0x14
/// only where the shot's player (+0x14 of what 0x82283A10 hands it, the
/// gun's +0x1C) is not 0; the same handle finds that player's camera in
/// the player pool 0x83657FA8. A soldier's gun has none.
pub fn launch_speed(velocity: f32, human_boost: f32, hers: bool) -> f32 {
    if hers {
        velocity * human_boost.max(1.0)
    } else {
        velocity
    }
}

impl Ammo {
    /// Its speed fired by the player: `Velocity` times `HumanBoost`
    /// (0x82297CF0 reads `ControllerVelocity` +8 and +0x14). From the 360
    /// code: `MaxVelocity` does not cap it there.
    pub fn human_speed(&self) -> f32 {
        launch_speed(self.velocity, self.human_boost, true)
    }

    /// The explosion it becomes: where it strikes, else when its timer
    /// goes.
    pub fn burst(&self) -> Option<Blast> {
        self.blast.or(self.timer_blast)
    }

    /// Its damage at `distance` metres flown. From the 360 code (the hit
    /// test, `Projectile_HitTest` 0x82296940): `Damage` up to
    /// `DamageDropoffStart`; past it, `DamageDropoff` less for every metre,
    /// over no more than `DamageDropoffStop` metres, and never under
    /// `DamageMinimum`. A round whose `DamageDropoff` is 0 keeps its
    /// `Damage`. The carbine round's 6 is 4.5 at 30 m and its minimum 3
    /// from 45 m (it was read before as a share of `Damage` lost by 50 m,
    /// inferred: 5.74 at 30 m).
    pub fn damage_at(&self, distance: f32) -> f32 {
        self.own_damage(false).at(distance)
    }

    /// What it does itself to what it strikes, its blast apart, `hers` or
    /// another's.
    pub fn own_damage(&self, hers: bool) -> OwnDamage {
        OwnDamage {
            damage: self.damage,
            least: self.damage_min,
            falloff: self.falloff,
            dropoff: self.dropoff,
            hero: if hers { self.hero } else { 1.0 },
        }
    }
}

/// What a round in flight does itself to what it strikes. From the 360
/// code (`Projectile_HitTest` 0x82296940): its `Damage` less its drop over
/// the metres flown ([`Ammo::damage_at`]), then times its `HeroMultiplier`
/// if the gun's holder is a player (the round's flag 0x80000, set by
/// 0x82298208 from the gun's +0x1C), whatever it strikes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OwnDamage {
    damage: f32,
    least: f32,
    falloff: (f32, f32),
    dropoff: f32,
    hero: f32,
}

impl OwnDamage {
    /// Its damage `flown` metres on.
    pub fn at(&self, flown: f32) -> f32 {
        let (start, stop) = self.falloff;
        let damage = if self.dropoff == 0.0 || flown <= start {
            self.damage
        } else {
            (self.damage - self.dropoff * (flown - start).min(stop)).max(self.least)
        };
        damage * self.hero
    }
}

/// Whether a round striking at `hit` along `dir` (unit) passes the head
/// node at `head` (`Hit_IsHeadshot` 0x8228BB90, from the 360 code): the
/// line from the hit point to the head, `d` metres, is within the angle
/// whose cosine is `d / sqrt(d² + 0.025)` of the round's: about
/// [`HEADSHOT_REACH`] off its line. A player's headshot does
/// [`HEADSHOT_SCALE`] times the damage (`Hit_Apply` 0x8228BFA8).
pub fn headshot(hit: Vec3, dir: Vec3, head: Vec3) -> bool {
    let to = head - hit;
    let d = to.length();
    if d < 1e-6 {
        return true;
    }
    to.dot(dir) / d >= d / (d * d + HEADSHOT_REACH * HEADSHOT_REACH).sqrt()
}

/// How far off a round's line the head node may be for a headshot,
/// metres: sqrt(0.025) (0x8228BB90).
pub const HEADSHOT_REACH: f32 = 0.158_113_88;
/// What a player's headshot multiplies the damage by (0x8228BFA8).
pub const HEADSHOT_SCALE: f32 = 1000.0;
/// The head node's name hash (0x8228BB90).
pub const HEAD_NODE: u32 = 0x705c_4508;

/// How a weapon's rounds travel, as its ammunition says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flight {
    /// A bullet: it strikes along the line at once.
    Round,
    /// A rocket or shell: it flies straight and bursts where it strikes.
    Straight,
    /// It falls as it flies (a grenade launcher's round).
    Lobbed,
    /// It turns after what it was locked on.
    Homing,
}

/// The cosine of the cone round a vehicle's nose an AI's fixed vehicle
/// gun fires inside, for its weapon's [`WeaponSpec::aim_ai`]: from the
/// 360 code, the weapon's build (0x823F8D90) keeps cos(`MaxAimAngleAi`),
/// and the AI's vehicle attack (0x822C95D8, 0x822CAB34) fires only when
/// the way to its target is that close to the nose, else turns to face
/// it. A vehicle gun whose angle is 0 keeps 0 (a quarter turn either way;
/// only hand-held weapons take 0.98 instead).
pub fn ai_aim_cosine(aim_ai: f32) -> f32 {
    if aim_ai == 0.0 { 0.0 } else { aim_ai.cos() }
}

/// How far off his facing a soldier fires a hand-held gun, radians, for
/// its [`WeaponSpec::aim_ai`]: from the 360 code, the weapon's build
/// (0x823F8D90) keeps cos(`MaxAimAngleAi`), or 0.98 (0x82DE8B2C) for a
/// hand-held weapon whose angle is 0, and the fire controller (0x822C95D8)
/// gives verdict 6 (off its arc, no shot) when the way to the target is
/// no closer to his facing than that cosine.
pub fn ai_hand_arc(aim_ai: f32) -> f32 {
    if aim_ai == 0.0 {
        0.98f32.acos()
    } else {
        aim_ai
    }
}

/// How much wider than its arc and tilt an AI's turret weapon may fire,
/// radians, for its weapon's [`WeaponSpec::aim_ai`]: from the 360 code,
/// 0x822EF8C8 widens the turret's limits, kept in degrees, by
/// acos(cos `MaxAimAngleAi`), in radians, so 15 degrees widens them by
/// 0.26 of a degree. The 360's mix of units, kept.
pub fn ai_turret_margin(aim_ai: f32) -> f32 {
    aim_ai.to_radians()
}

/// A gun: any weapon template with a `WeaponProjectileBase`.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponSpec {
    pub template: u32,
    pub name: String,
    /// `ModelName`, if it has one.
    pub model: Option<u32>,
    /// `Equipment`'s carry class: `Rifle`, `Pistol`, `Rocket` (name hash).
    pub class: Option<u32>,
    /// `Equipment`'s name for its clips (name hash): the `bullpup rifle`,
    /// `shotgun` and `revolver` have reloads of their own in the on-foot
    /// table.
    pub clip_name: Option<u32>,
    /// One shot a pull (`FireType` 1).
    pub semi: bool,
    pub rate_of_fire: f32,
    /// How far off an AI's aim it may fire, radians (`MaxAimAngleAi`,
    /// 15 degrees when its record gives none; the firing record's +0x18,
    /// schema 0x823EED38). From the 360 code ([`ai_aim_cosine`]).
    pub aim_ai: f32,
    pub clip: u32,
    pub reserve_clips: u32,
    pub pellets: u32,
    /// Rounds a reload puts in (0: the whole clip).
    pub rounds_per_reload: u32,
    /// `WeaponScatter`'s first field, `LowSkillScatter` (the sniper
    /// rifle's 0.1, the carbine's 1, the shotgun's 3.5). Round 17 read it as the cone; the
    /// cone is now [`Feel::cone`], from the named fields.
    pub scatter: f32,
    pub ammo: Ammo,
    /// Seconds to lock on (`HomingWeapon` `LockOnTime`), and how far.
    pub lock_on: Option<(f32, f32)>,
    /// Its whole `HomingWeapon` record, if it has one.
    pub seeker: Option<Seeker>,
    /// Rounds an ammunition pickup of it gives (its `Pickup` of type 1).
    pub pickup: Option<u32>,
    /// Its shots' sound, muzzle flash and scatter.
    pub feel: Feel,
    /// How soldiers fire it (`WeaponHint`), if its template says.
    pub hint: Option<FireHint>,
    /// What the HUD shows of it in her hands (`WeaponUI`), if its
    /// template says.
    pub ui: Option<GunUi>,
    /// How far its aim is helped onto a target (`HumanCameraModifier`),
    /// if its template says.
    pub assist: Option<AimAssist>,
    /// How it sets her camera (`HumanCameraModifier`), if its template
    /// says.
    pub camera: Option<CameraFeel>,
    /// Its scope's zoom (`WeaponScope`: `MinZoomLevel`, `MaxZoomLevel`,
    /// `ZoomMultiplier`, `StartingZoom`, `bContinuous`, the names its
    /// reader 0x823EF900 asks for in its record's order; the sniper
    /// rifles' 4 and 8, the anti-material rifle's 5 and 10; no other gun
    /// has a scope). The 360 looks through it with the binocular camera
    /// ([`crate::binocular_camera`]).
    pub scope: Option<crate::binocular_camera::ZoomParams>,
}

/// A gun's aim assist, from its `HumanCameraModifier`: the named fields
/// `AimAssist`, `HorizontalAimAssistClose`, `VerticalAimAssistClose`,
/// `HorizontalAimAssistFar` and `VerticalAimAssistFar` (names from
/// samples: found by hashing, gap rounds 1 and 13).
///
/// From the 360 code: the values only pick one of the on-foot camera's
/// three built-in sets ([`AimAssist::set`], 0x824C3E98); the vertical
/// values change nothing. The assist itself is a pull on the camera's
/// yaw ([`crate::aim_assist`]), never on the round. From samples: all 24
/// guns with the fields have `AimAssist` 3; the machine pistols (2 close,
/// 0 far) pick set 1, the rifles (0.5 to 1 close, 1.5 far) set 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimAssist {
    pub level: u32,
    pub close: [f32; 2],
    pub far: [f32; 2],
}

impl AimAssist {
    /// The camera's set it picks ([`crate::aim_assist::pick`]).
    pub fn set(&self) -> usize {
        crate::aim_assist::pick(self.level, self.close[0], self.far[0])
    }
}

/// How a gun sets her camera, from its `HumanCameraModifier` (names found
/// by hashing, gap round 1; values from samples, gap-list sweep: 44
/// records, 14 distinct). `FOV` is 1 on every one; `CrouchFov` 0.4 (the
/// Combat Rifle, the Laser Designator) to 0.9 (the Machine Pistol), the
/// sniper rifles 0.5. Read as shares of the lens' field of view standing
/// and aiming (inferred: "crouch" is the game's word for the aimed stance,
/// the pad layout's LT, and the scoped guns narrow most). The look speeds
/// (`YawSpeed`, `PitchSpeed`; `CrouchYawSpeed`, `CrouchPitchSpeed`), 0.35
/// (RPG) to 1.5 (pistols) standing and 0.25 to 0.95 aiming, read as
/// shares of her turning speed (inferred). `CameraShakeScale` is 1 on
/// every record and `RotationSpeed` a whole 3: not read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFeel {
    /// The lens' share standing and aiming (`FOV`, `CrouchFov`).
    pub fov: f32,
    pub aim_fov: f32,
    /// Turning speed shares, sideways and up, standing and aiming.
    pub look: [f32; 2],
    pub aim_look: [f32; 2],
}

/// `HumanCameraModifier`'s aim-assist fields ([`AimAssist`]).
const ASSIST: &str = "AimAssist";
const ASSIST_CLOSE: [&str; 2] = ["HorizontalAimAssistClose", "VerticalAimAssistClose"];
const ASSIST_FAR: [&str; 2] = ["HorizontalAimAssistFar", "VerticalAimAssistFar"];

/// A gun's `WeaponUI`: the gun box's picture of it and its reticle, as
/// name hashes of their textures (the pistol's `weapons_pistol_1` and
/// `reticle_bullets`, the shotgun's `weapons_shotgun_1` and
/// `reticle_shotgun`), and whether the reticle has its crosshair (the
/// shotgun's and the launchers' have none). From samples (PC data,
/// playtest 4). The record's fields, in order: `texture`,
/// `ReticleTexture`, `ReticleHealthType`, `ReticleType`, one unnamed and
/// `bReticleCrosshair`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GunUi {
    pub icon: u32,
    pub reticle: u32,
    pub crosshair: bool,
    /// `ReticleType`, as the 360's weapon-equipped event reads it
    /// (`0x8234F458`): 1 the homing launchers' lock-on reticle, 3 the
    /// laser's, 4 none, anything else the normal one. From the data: 0
    /// for the guns, 1 for the Stinger and the mounted missile launchers,
    /// 2 for the TOW launchers, 3 for the Laser Designator.
    pub reticle_type: u32,
    /// `ReticleHealthType`: 1 the straight target-health bar under the
    /// reticle, anything else the curved one (the same event).
    pub health_type: u32,
}

/// `WeaponUI`'s reticle texture field, `ReticleTexture`.
const UI_RETICLE: u32 = 0x0e36_56d4;

/// How a soldier fires a gun, from its template's `WeaponHint` (names
/// found by hashing guesses, gap round 13; the carbine's values in
/// brackets): within what range, and in bursts of how long with what
/// pauses between, far off and close in.
///
/// Provenance: the names and values are the template's (from samples).
/// That the lengths are seconds is inferred from the names and values
/// (the carbine's 0.3 s burst is 3 rounds at its 562 a minute, the
/// minigun's 2 s 30 at 900); that a negative close length means "as far
/// off" is inferred (it is -1 or a length, never 0). From the 360 code,
/// the AI's fire control runs each length straight from the close value
/// at `MinFireRange` to the far one at `FireRange` ([`FireHint::cycle`],
/// 0x822F0098); [`FireHint::burst`]'s close-or-far pair is for the
/// examples' tables only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireHint {
    /// Nearest and farthest a soldier fires it at, metres (`MinFireRange`
    /// 1, `FireRange` 70).
    pub min_range: f32,
    pub range: f32,
    /// `FireAngle`'s word (0, 1 or 2: the carbine's 0, the assault
    /// rifle's 2; a whole number, so not degrees; meaning unknown, unused).
    pub angle: u32,
    /// A burst's length and the pause after it, seconds
    /// (`BurstOnLength` 0.3, `BurstOffLength` 4.5).
    pub on: f32,
    pub off: f32,
    /// The same at close range (`BurstOnCloseLength` -1,
    /// `BurstOffCloseLength` 0.75); below 0, as far off.
    pub on_close: f32,
    pub off_close: f32,
    /// How well it does against a target of no, light, medium and heavy
    /// armour, 0 to 3 (`ArmorNone`, `ArmorLight`, `ArmorMedium`,
    /// `ArmorHeavy`: four 2-bit fields of one word, names found by hashing,
    /// gap-list sweep). The carbine's 3, 1, 0, 0; the pistol's 2, 0, 0, 0;
    /// the AT rocket's 1, 3, 3, 3; the Stinger's 1, 3, 2, 0. Read as the
    /// AI's rating of the gun by its target (inferred from the names and
    /// the values: rifles against people, launchers against armour). Not
    /// used: which armour class a vehicle or a person is has not been
    /// read.
    pub against: [u32; 4],
    /// `SingleShotWeapon` (@20): one round a burst (its burst length
    /// taken as none, 0x822F0098).
    pub single: bool,
    /// The two unnamed words at @0 and @4 (fields 63e66df5, f34f9919):
    /// what kind of target and what domain the weapon is for, matched
    /// against the target's `ObjectHint` words at the same places (its
    /// @0: 2 vehicle, 3 human; @4: 2 ground, 3 air) by the AI's threat
    /// rating (0x822EC060, [`crate::ai_target::weapon_threat`]); 1 is any
    /// (rifles 3 and 1, the AT rocket 1 and 2). Meaning from the 360 code
    /// and the values; names not found.
    pub kinds: [u32; 2],
}
// Also in `WeaponHint`, named by hashing (gap-list sweep) and not read:
// `SingleShotWeapon` (read: [`FireHint::single`]; @20: 1 on the 31
// records whose `BurstOnLength` is 0 but the rocket pod's). Unnamed: @24
// (1 on the guided missiles only).

/// `WeaponHint`'s @0 and @4 fields ([`FireHint::kinds`]), by hash.
const KINDS: [u32; 2] = [0x63e6_6df5, 0xf34f_9919];

/// A launcher a soldier carries beside his gun (an `EquipmentLink` to a
/// weapon firing rockets or missiles: the AT soldiers' `AT Rocket`), and
/// how he fires it: its `WeaponHint` (when to reach for it, by the
/// [`FireHint::against`] ratings) and its round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcLauncher {
    pub template: u32,
    /// Its template's model (name hash): where its rounds leave from, its
    /// fire node as he holds it.
    pub model: Option<u32>,
    /// Its `HomingWeapon` record: a homing launcher locks before it fires.
    pub seeker: Option<Seeker>,
    pub hint: FireHint,
    /// Shots a minute (its `RateOfFire`).
    pub rate_of_fire: f32,
    pub ammo: Ammo,
    /// Its shots' sound set and flash.
    pub feel: Feel,
}

impl NpcLauncher {
    /// Gun `w`'s, if it fires rockets flying straight or homing and its
    /// template gives a `WeaponHint`.
    pub fn of(w: &WeaponSpec) -> Option<Self> {
        matches!(w.flight(), Flight::Straight | Flight::Homing).then_some(())?;
        Some(Self {
            template: w.template,
            model: w.model,
            seeker: w.seeker,
            hint: w.hint?,
            rate_of_fire: 60.0 / w.gap().max(1e-3),
            ammo: w.ammo,
            feel: w.feel,
        })
    }
}

/// A `HomingWeapon` record (360 0x822938C0, 0x82294318).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seeker {
    /// What it locks on: 1 ground signatures, 2 air (the AT missiles 1;
    /// the Stinger, AA missiles and SAM 2); 3 the TOW's own guidance, 4
    /// the grapple's.
    pub kind: u32,
    /// The least signature of its kind a target must show (0: any).
    pub min_signature: f32,
    /// Its cone's half-angle, degrees.
    pub cone: f32,
    /// How far, metres.
    pub range: f32,
    /// Seconds to lock on (`LockOnTime`).
    pub lock_time: f32,
}

/// The [`Seeker::kind`] of a wire-guided weapon (the TOW): its missiles
/// fly at where its holder aims (360 0x82294C98).
pub const TOW: u32 = 3;

impl Seeker {
    /// Whether it locks on a target's signature (kinds 1 and 2).
    pub fn locks(&self) -> bool {
        matches!(self.kind, 1 | 2)
    }
}

/// Template `name`'s homing signatures (ground, air) among `targets`,
/// else the lowest id's of `model`'s templates that have them.
pub fn homing_signature(targets: &[HomingTarget], name: &str, model: u32) -> Option<[f32; 2]> {
    targets
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .or_else(|| {
            targets
                .iter()
                .filter(|t| t.model == Some(model))
                .min_by_key(|t| t.template)
        })
        .map(|t| t.signature)
}

/// A template's `HomingTarget` record: what homing weapons see of it.
#[derive(Clone, Debug, PartialEq)]
pub struct HomingTarget {
    pub template: u32,
    pub name: String,
    pub model: Option<u32>,
    /// Ground and air signatures.
    pub signature: [f32; 2],
}

/// `WeaponHint`'s armour ratings ([`FireHint::against`]).
const AGAINST: [&str; 4] = ["ArmorNone", "ArmorLight", "ArmorMedium", "ArmorHeavy"];

impl FireHint {
    /// Template `id`'s, from the `WeaponHint` table.
    pub(crate) fn read(hint: &Table<'_>, id: u32) -> Option<Self> {
        let r = *hint.of_template(id).first()?;
        let f = |name: &str| hint.float(r, name_hash(name));
        Some(Self {
            min_range: f("MinFireRange")?,
            range: f("FireRange")?,
            angle: hint.word(r, name_hash("FireAngle")).unwrap_or(0),
            on: f("BurstOnLength")?,
            off: f("BurstOffLength")?,
            on_close: f("BurstOnCloseLength")?,
            off_close: f("BurstOffCloseLength")?,
            against: AGAINST.map(|n| hint.word(r, name_hash(n)).unwrap_or(0)),
            kinds: KINDS.map(|h| hint.word(r, h).unwrap_or(0)),
            single: hint.word(r, name_hash("SingleShotWeapon")) == Some(1),
        })
    }

    /// A burst's length and the pause after it, seconds, far off or
    /// `close`.
    pub fn burst(&self, close: bool) -> (f32, f32) {
        let pick = |near: f32, far: f32| if close && near >= 0.0 { near } else { far };
        (
            pick(self.on_close, self.on).max(0.0),
            pick(self.off_close, self.off).max(0.0),
        )
    }

    /// Rounds a burst fires `gap` seconds apart: as many as start within
    /// its length (the first at once), so a length of 0 is one round.
    pub fn rounds(&self, gap: f32, close: bool) -> u32 {
        let (on, _) = self.burst(close);
        (on / gap.max(1e-3) + 1e-3).floor() as u32 + 1
    }

    /// A burst's length and the pause after it, seconds, as the AI's fire
    /// control works them out for a target `dist` metres off (0x822F0098):
    /// each the close value at `MinFireRange`, the far one at `FireRange`,
    /// straight between, unless the close value is -1 (then the far one
    /// throughout). A single-shot weapon's burst is none. With no hint,
    /// 2 s and 2 s ([`FireHint::NO_HINT`]).
    pub fn cycle(hint: Option<&Self>, dist: f32) -> (f32, f32) {
        let Some(h) = hint else {
            return Self::NO_HINT;
        };
        let t = (dist - h.min_range) / (h.range - h.min_range);
        // Past 1 (or not a number) it is 1, below 0 it is 0.
        let t = if t < 1.0 { t.max(0.0) } else { 1.0 };
        let lerp = |near: f32, far: f32| {
            if near == -1.0 {
                far
            } else {
                (far - near) * t + near
            }
        };
        let on = if h.single {
            0.0
        } else {
            lerp(h.on_close, h.on)
        };
        (on, lerp(h.off_close, h.off))
    }

    /// The burst and pause of a weapon with no `WeaponHint` (0x822F0098's
    /// 2.0 for both).
    pub const NO_HINT: (f32, f32) = (2.0, 2.0);

    /// The share of the time a soldier who keeps firing spends in bursts.
    pub fn firing_share(&self, gap: f32, close: bool) -> f32 {
        let (_, off) = self.burst(close);
        let firing = self.rounds(gap, close) as f32 * gap;
        firing / (firing + off).max(1e-3)
    }
}

/// What an AI's fire control does with its trigger this frame
/// (0x822AE598's modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Mode 1: one round (a single-shot weapon as its cycle starts).
    One,
    /// Mode 2: held, the weapon firing at its own rate.
    Hold,
    /// Mode 3: let go.
    Off,
}

/// A gun's cooldown over one frame, as the 360's gun update runs it
/// (`Gun_Update` 0x8227F958, the weapon state's +0x2C, seconds): it loses
/// `dt`, and while the trigger is up it stops at 0, so an idle gun saves
/// up no shots. While the trigger is held it goes below 0, and that carries
/// into the next shots ([`gun_shots`]). From the 360 code.
pub fn gun_cool(left: f32, dt: f32, held: bool) -> f32 {
    let left = left - dt;
    if held { left } else { left.max(0.0) }
}

/// The shots a held gun fires this frame, as the 360's shot loop does
/// (`Gun_ShotLoop` 0x82283A10), with its cooldown `left` ([`gun_cool`]),
/// `gap` seconds between shots (60 / `RateOfFire`) and `rounds` in its
/// clip. From the 360 code:
///
/// - The first shot of a pull (`first`) sets the cooldown to 0.
/// - Each shot is `max(0, -left)` late (what it returns, a round started
///   that much further along its flight), takes a round and adds `gap`.
/// - An automatic gun goes on in the same frame while it is ready (a round
///   in the clip and the cooldown at or under 0, `Gun_Ready` 0x8227F908);
///   a semi-automatic one (`FireType` 1, `auto` false) fires one.
///
/// A fast gun thus keeps its full rate at any frame rate. Nothing is fired
/// unless the gun is ready.
pub fn gun_shots(left: &mut f32, gap: f32, rounds: u32, first: bool, auto: bool) -> Vec<f32> {
    let mut late = Vec::new();
    if rounds == 0 || *left > 0.0 {
        return late;
    }
    if first {
        *left = 0.0;
    }
    let gap = gap.max(1e-3);
    while (late.len() as u32) < rounds && *left <= 0.0 {
        late.push((-*left).max(0.0));
        *left += gap;
        if !auto {
            break;
        }
    }
    late
}

/// How far past a hit on a vehicle a round is cast on to reach its riders,
/// metres (`Hit_IntoVehicle` 0x8228BD70 casts from this far before the
/// hit to this far after it). From the 360 code.
pub const INTO_VEHICLE_REACH: f32 = 2.0;

/// A seated rider's body, as rounds, sight lines and looks meet it: the
/// capsule their `HumanPhys` phantom takes while seated, in their own frame
/// (its upper end `a`, its lower end `b`, [`SeatedBody::RADIUS`]).
///
/// From the 360 code (0x821796D8): it is made from the rider's own pose
/// then, between two of its nodes, [`crate::death::UPPER_NODE`] and
/// [`crate::death::PELVIS_NODE`]: over the middle of the two, from 0.2 m
/// (0x820B8054) over the upper one down to 0.5 m (0x820D9EDC) under the
/// pelvis, ends and all. So a gunner standing in his hatch is hit where he
/// stands, however low his seat is in the hull. A Xenia runtime read of one
/// agrees ([`SeatedBody::READ`]). It is asked for once, from the rider's
/// record (+0x50, 0x8242BD40). Inferred: the pose now stands for the pose
/// when it was asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatedBody {
    pub a: m2_math::glam::Vec3,
    pub b: m2_math::glam::Vec3,
}

impl SeatedBody {
    /// The phantom's radius (+0x2AC), metres.
    pub const RADIUS: f32 = 0.4;
    /// The one a Xenia runtime read found (the riders research, round 4),
    /// for a rider whose pose isn't at hand.
    pub const READ: Self = Self {
        a: m2_math::glam::Vec3::new(0.0159, 1.5453, -0.2428),
        b: m2_math::glam::Vec3::new(0.0159, 1.0744, -0.2428),
    };

    /// From where the pose has its upper node and its pelvis.
    pub fn of(upper: m2_math::glam::Vec3, pelvis: m2_math::glam::Vec3) -> Self {
        let mid = (upper + pelvis) * 0.5;
        Self {
            a: mid.with_y(upper.y + 0.2 - Self::RADIUS),
            b: mid.with_y(pelvis.y - 0.5 + Self::RADIUS),
        }
    }

    /// In the world, for a rider at `frame`: one end, the segment to the
    /// other, the radius.
    pub fn at(self, frame: m2_math::glam::Mat4) -> (m2_math::glam::Vec3, m2_math::glam::Vec3, f32) {
        let a = frame.transform_point3(self.a);
        (a, frame.transform_point3(self.b) - a, Self::RADIUS)
    }
}

/// Whether a round of `DamageKey` `round` striking a vehicle whose
/// `ModifierKey` is `row` goes on into it to hit who rides inside, as the
/// 360's hit applies it (`Hit_Apply` 0x8228BFA8): a `Bullet` into a `Car`,
/// a `BulletLarge` into a `Car` or an `Armor` target. From the 360 code.
/// Not checked here: for a `Bullet` into a `Car` and a `BulletLarge` into
/// an `Armor` target the 360 also needs the hit record's volume (+0x4C:
/// the first volume the round's path passes through, from 0x821E59A8; not
/// a model node) to be none, 0x1BAC1BC7 or 0x3E748631, and which volumes
/// those are is not known. A rider in a `bIsRiderVulnerable` seat is
/// struck in the world instead (`m2-alpha`'s `exposed_rider_hit`).
pub fn goes_into_vehicle(round: u32, row: u32) -> bool {
    let (car, armor) = (name_hash("Car"), name_hash("Armor"));
    if round == name_hash("Bullet") {
        row == car
    } else if round == name_hash("BulletLarge") {
        row == car || row == armor
    } else {
        false
    }
}

/// An AI gunner's fire cycle (its mind's +0x84 and +0x88, as `HeliAttack`
/// keeps them, 0x822B0578): each time the cycle runs out a new one
/// starts, its burst [`FireHint::cycle`]'s length, the next after the
/// burst and the pause; the pause twice as long when it is out of her
/// view (0x822F0098) and a fifth as long on an attack run. Inferred: that
/// both count down with the frame (where the 360 counts them down is not
/// traced).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireCycle {
    pub cycle: f32,
    pub burst: f32,
}

impl FireCycle {
    /// Its timers `dt` on.
    pub fn tick(&mut self, dt: f32) {
        self.cycle -= dt;
        self.burst -= dt;
    }

    /// The trigger this frame for a weapon of `hint` at a target `dist`
    /// off, `seen` or not, on a `run` or not.
    pub fn trigger(
        &mut self,
        hint: Option<&FireHint>,
        dist: f32,
        seen: bool,
        run: bool,
    ) -> Trigger {
        let (on, mut off) = FireHint::cycle(hint, dist);
        if !seen {
            off *= 2.0;
        }
        if run {
            off *= 0.2;
        }
        let mut t = Trigger::Off;
        if self.cycle <= 0.0 {
            self.burst = on;
            self.cycle = off + on;
            if hint.is_some_and(|h| h.single) {
                t = Trigger::One;
            }
        }
        if self.burst > 0.0 {
            t = Trigger::Hold;
        }
        t
    }
}

/// An AI rider's clip in a vehicle's weapon: the rounds left in it, and
/// how a pilot and a gunner reload it.
///
/// Provenance, from the 360 code:
/// - A weapon's clip (its runtime weapon +0x30) starts full, its
///   `WeaponProjectileBase` `iClipSize` (+0x1C; 0x82285800). Every shot
///   takes one round (the shot loop 0x82283A10, however many projectiles
///   the shot throws), and a weapon with none left cannot fire
///   (0x8227F908: rounds above 0 and its shot timer run out).
/// - Weapons fired in turn (the links coupled after the first) are each
///   their own weapon, with their own clip, the shot going to the one
///   whose turn it is (0x822835D0, 0x8365622C): the group holds
///   `iClipSize` rounds for each mount ([`AiClip::size`]). Inferred: that
///   their turns share the rounds out evenly enough that the group runs
///   dry together.
/// - A reload ([`AiClip::reload`]) refills the clip at once for any weapon
///   that is no hand-held `Equipment` (0x82285548 skips the reload clip,
///   0x822853F8, 0x82285118; the runtime weapon's flag 0x1000, set by
///   0x823F8D90 only where an `Equipment` record exists). Its reserve is
///   not spent: every mounted weapon's `MaxAmmoReserve` is 0, so it
///   reloads only because its owner never runs out (0x8227F600 asks the
///   set 0x83657F28, which a thing with an `Ai` component is put in,
///   0x82400128, as `SetInfiniteAmmo` 0x823305F0 puts one). Inferred: that
///   every AI vehicle is so (0x82400128's caller is a vtable slot whose
///   class is not named).
/// - A pilot (`HeliAttack` 0x822B0578, fire mode 3 of 0x822AE598) asks
///   for a reload every frame its trigger is let go
///   ([`AiClip::pilot_off`]): a clip it has fired from is full again
///   after each burst.
/// - A gunner (0x822C95D8) reloads only once the clip is empty (its
///   slot's flag 0x200, from 0x822EDBC0): then, its own timer run out, it
///   lets go of the trigger, sets the timer to 0.5 s and asks for the
///   reload, firing nothing that frame ([`AiClip::gunner_empty`]).
///   Inferred: that the timer counts down with the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AiClip {
    /// Rounds left; `None` until first asked (full).
    pub left: Option<u32>,
    /// A gunner's reload timer, seconds.
    pub wait: f32,
}

impl AiClip {
    /// A gunner's wait after asking for a reload (0x822C95D8, 0x820D9EDC).
    pub const GUNNER_WAIT: f32 = 0.5;

    /// The rounds a full clip of mount `m` holds: its `iClipSize` for each
    /// mount it fires in turn.
    pub fn size(m: &Mounted) -> u32 {
        m.weapon.clip.max(1) * (m.nodes.len().max(1) as u32)
    }

    /// Its timer `dt` on.
    pub fn tick(&mut self, dt: f32) {
        self.wait -= dt;
    }

    /// Rounds left, of a clip of `size`.
    pub fn rounds(&mut self, size: u32) -> u32 {
        *self.left.get_or_insert(size)
    }

    /// Whether it can fire, from a clip of `size`.
    pub fn can_fire(&mut self, size: u32) -> bool {
        self.rounds(size) > 0
    }

    /// One shot fired, from a clip of `size`.
    pub fn shot(&mut self, size: u32) {
        let left = self.rounds(size);
        self.left = Some(left.saturating_sub(1));
    }

    /// Refilled to `size` (a mounted weapon's reload, at once).
    pub fn reload(&mut self, size: u32) {
        self.left = Some(size);
    }

    /// A pilot's trigger let go: its clip refilled.
    pub fn pilot_off(&mut self, size: u32) {
        self.reload(size);
    }

    /// A gunner's turn to fire from a clip of `size`: when it is empty and
    /// his timer has run out, he reloads, waits [`Self::GUNNER_WAIT`]
    /// before he may again, and fires nothing this frame. True when he may
    /// fire.
    pub fn gunner_empty(&mut self, size: u32) -> bool {
        if self.rounds(size) > 0 {
            return true;
        }
        if self.wait < 0.0 {
            self.wait = Self::GUNNER_WAIT;
            self.reload(size);
        }
        false
    }
}

/// Where a soldier's aim wanders off his target, as the 360's AI aims a
/// gun (0x822BFD90, every think): an offset in the plane square to his
/// line to the target, metres sideways and up, sprung towards a point
/// picked at random and picked again once reached.
///
/// From the 360 code:
///
/// - How badly he aims ([`AimWander::miss`]): `s = (1 - a) k + a`, `a`
///   0.7 of what his `Accuracy` lacks of 1 and `k` his `Honorable` (the
///   AI attributes' field after `Accuracy`, registered 0.8: 0x823ED6A0)
///   times how much the target faces away from him, `(cos + 1) / 2` of
///   the angle between its facing and his line to it (0x822BFAC0): a
///   target with its back to him is missed by the honourable.
/// - The point aimed for (0x822BFCA8): at an angle `pi/2 + 0.3 pi n1`
///   from his side, out `(n2 w + r) / (0.8 sin + 1.6)`, `n1` and `n2`
///   normal picks, `r = (14 k + 1) s` and `w = 2 s (1 - s)`.
/// - Its spring (0x822BFFC0): its pull is the gap to that point times
///   0.3 plus the gap's change since the step before times 50, over the
///   step; its speed is held to 5 m/s; within `sqrt(0.1 w + 0.05)` of the
///   point it picks again.
/// - Applied to the aim point times `(d - 2) / 38` of his distance `d`
///   to it, nothing within 2 m and all of it from 40 m.
///
/// Not ported: the 360 aims a soldier missing by more than half
/// (`s > 0.5`) at an object of one kind (its table 0x83653778) lying
/// within 10 m of his target where there is one (0x822BF8A0); which
/// objects those are is not read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AimWander {
    /// The offset now, metres: sideways (right of his line), up.
    pub at: [f32; 2],
    speed: [f32; 2],
    goal: Option<[f32; 2]>,
    gap: [f32; 2],
}

impl AimWander {
    /// The 360's `s` for a soldier of `accuracy` and `honorable` shooting
    /// at a target facing `away` (the cosine of the angle between its
    /// facing and his line to it; 0 for a target that has no facing).
    pub fn miss(accuracy: f32, honorable: f32, away: f32) -> (f32, f32) {
        let k = (honorable * (away + 1.0) * 0.5).max(0.0);
        let a = (1.0 - accuracy) * 0.7;
        ((1.0 - a) * k + a, k)
    }

    /// The point it aims for, given its `s` and `k` ([`Self::miss`]) and
    /// two normal picks.
    pub fn goal(s: f32, k: f32, n1: f32, n2: f32) -> [f32; 2] {
        let r = (k * 14.0 + 1.0) * s;
        let w = 2.0 * (0.25 - (s - 0.5) * (s - 0.5));
        let angle = std::f32::consts::FRAC_PI_2 + n1 * std::f32::consts::FRAC_PI_2 * 0.6;
        let (sin, cos) = angle.sin_cos();
        let out = (n2 * w + r) / (sin * 0.8 + 1.6);
        [cos * out, sin * out]
    }

    /// One think `dt` seconds long for a soldier whose `s` and `k` are as
    /// given; `normal` gives normal picks for a new point.
    pub fn step(&mut self, s: f32, k: f32, dt: f32, mut normal: impl FnMut() -> f32) {
        let goal = match self.goal {
            Some(g) => g,
            None => {
                let n1 = normal();
                let n2 = normal();
                let g = Self::goal(s, k, n1, n2);
                self.goal = Some(g);
                g
            }
        };
        let w = 2.0 * (0.25 - (s - 0.5) * (s - 0.5));
        let gap = [goal[0] - self.at[0], goal[1] - self.at[1]];
        for ((v, g), was) in self.speed.iter_mut().zip(gap).zip(self.gap) {
            *v += (g * 0.3 + (g - was) * 50.0) * dt;
        }
        self.gap = gap;
        let fast = self.speed[0] * self.speed[0] + self.speed[1] * self.speed[1];
        if fast > 25.0 {
            let k = 5.0 / (fast + 1e-4).sqrt();
            self.speed = [self.speed[0] * k, self.speed[1] * k];
        }
        for (at, v) in self.at.iter_mut().zip(self.speed) {
            *at += v * dt;
        }
        let left = [goal[0] - self.at[0], goal[1] - self.at[1]];
        if left[0] * left[0] + left[1] * left[1] < w * 0.1 + 0.05 {
            self.goal = None;
        }
    }

    /// Where he aims for a target at `target`, shooting from `from`.
    pub fn aim(&self, from: Vec3, target: Vec3) -> Vec3 {
        let line = target - from;
        let d = line.length();
        let scale = ((d - 2.0) / 38.0).clamp(0.0, 1.0);
        if scale <= 0.0 {
            return target;
        }
        let ahead = line / d;
        let side = Vec3::new(ahead.z, 0.0, -ahead.x).normalize_or(Vec3::X);
        let up = ahead.cross(side).normalize_or(Vec3::Y);
        target + (side * self.at[0] + up * self.at[1]) * scale
    }
}

/// A normal pick from uniform ones in [-0.5, 0.5) (the polar method, as
/// the 360's 0x82856570).
pub fn normal_pick(mut uniform: impl FnMut() -> f32) -> f32 {
    loop {
        let x = uniform() * 2.0;
        let y = uniform() * 2.0;
        let s = x * x + y * y;
        if s > 0.0 && s < 1.0 {
            return x * (-2.0 * s.ln() / s).sqrt();
        }
    }
}

impl WeaponSpec {
    pub fn flight(&self) -> Flight {
        let a = &self.ammo;
        if a.homing.is_some() || self.lock_on.is_some() {
            Flight::Homing
        } else if a.burst().is_none() {
            Flight::Round
        } else if a.gravity > 0.0 {
            Flight::Lobbed
        } else {
            Flight::Straight
        }
    }

    /// Seconds between shots.
    pub fn gap(&self) -> f32 {
        60.0 / self.rate_of_fire.max(1.0)
    }

    /// Whether people carry it in the launcher's place: it fires rockets
    /// or lobbed rounds, not bullets.
    pub fn is_launcher(&self) -> bool {
        self.flight() != Flight::Round
    }
}

/// A thrown weapon: any template with a `WeaponThrown`.
#[derive(Clone, Debug, PartialEq)]
pub struct Throwable {
    pub template: u32,
    pub name: String,
    pub model: Option<u32>,
    /// What leaves her hand.
    pub ammo: Ammo,
    /// How many she carries (`MaxAmmoReserve`).
    pub max: u32,
    /// The throw's speed at the reticle's three pitches, and those pitches
    /// (degrees), and how far above the aim it leaves (`ThrowAngle`).
    pub speeds: [f32; 3],
    pub pitches: [f32; 3],
    pub throw_angle: f32,
    /// `bCook` (record +0x30). From the 360 code, the one place it is
    /// read: spawned in her hand (`Thrown_SpawnInHand` 0x8227F1C8), its
    /// bit 0x40 puts the item on the left-hand attach point (0xFA761573)
    /// instead of the right (0xF450ED0D). No fuse or throw code reads it
    /// (the grab, hold and release path, `Weapon_StopFire` 0x822832F8).
    /// Inferred: how the loader packs the word into that bit.
    pub cook: bool,
    /// What sets it off (`TriggerTemplate`: C4's detonator).
    pub detonator: Option<u32>,
    /// The detonator's model (its template's), held up as she sets the
    /// charges off.
    pub detonator_model: Option<u32>,
    /// What it becomes once it has lain long enough (the proximity mine's
    /// planted mine), and how near something must come to set that off.
    pub planted: Option<(Ammo, f32)>,
    /// `GravityScale` (+0x2C): how much harder than the world it falls
    /// ([`crate::physics::thrown_gravity`]); [`DEFAULT_GRAVITY_SCALE`]
    /// unless the record says.
    pub gravity_scale: f32,
    /// Its `WeaponUI` record's `texture`: the HUD's icon for it.
    pub icon: Option<u32>,
}

/// `WeaponThrown`'s `GravityScale` where a record has none (kit.md).
pub const DEFAULT_GRAVITY_SCALE: f32 = 2.0;

impl Throwable {
    /// Its throw speed leaving her hand at `pitch` degrees (her aim plus
    /// `ThrowAngle`, held to +-90: [`Throwable::launch_pitch`]). From the
    /// 360 code (0x82432A78): at or below the middle pitch, `t` is how far
    /// the pitch is from the lowest to the middle, else from the middle to
    /// the highest, held to 0..1; the speed eases between that part's two
    /// speeds by `t^2 (3 - 2t)` (it was read as straight before,
    /// inferred). A part under 0.0001 degrees wide gives its upper speed
    /// below the middle, its lower one above.
    pub fn speed_at(&self, pitch: f32) -> f32 {
        let [p0, p1, p2] = self.pitches;
        let [s0, s1, s2] = self.speeds;
        let (a, b, t) = if p1 < pitch {
            let span = p2 - p1;
            let t = if span > 1e-4 {
                ((pitch - p1) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (s1, s2, t)
        } else {
            let span = p1 - p0;
            let t = if span > 1e-4 {
                ((pitch - p0) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            (s0, s1, t)
        };
        a + (b - a) * t * t * (3.0 - 2.0 * t)
    }

    /// The pitch it leaves her hand at, degrees, aimed `aim` degrees up:
    /// `aim` plus its `ThrowAngle`, held to +-90 (0x82432A78).
    pub fn launch_pitch(&self, aim: f32) -> f32 {
        (aim + self.throw_angle).clamp(-90.0, 90.0)
    }
}

/// A weapon a vehicle mounts: its link name, template and hardpoint node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mount {
    pub link: u32,
    pub weapon: u32,
    pub hardpoint: u32,
}

/// A `WeaponCoupling` record (schema 0x823F1418): the weapon of link
/// `next` is fired with that of link `link`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coupling {
    pub link: u32,
    pub next: u32,
    /// Its `Type` is 1: the chain it starts fires one weapon a shot, each
    /// in its turn. Else every weapon of it fires at each shot
    /// ([`mounted`]).
    pub in_turn: bool,
}

/// Template `id`'s records in the `WeaponCoupling` table.
fn couplings_of(table: &Table, id: u32) -> Vec<Coupling> {
    (table.of_template(id).iter())
        .filter_map(|r| {
            Some(Coupling {
                link: table.word(r, COUPLE_FROM)?,
                next: table.word(r, COUPLE_TO)?,
                in_turn: table.word(r, name_hash("Type")) == Some(1),
            })
        })
        .collect()
}

/// What a vehicle fights with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Armament {
    pub mounts: Vec<Mount>,
    /// Which link names fire with which, in turn or together.
    pub couplings: Vec<Coupling>,
    /// Per seat (its `SeatLink` name hash: `seat_driver`): the link names
    /// its rider fires, first the `Priority` 0 one.
    pub seats: Vec<(u32, Vec<u32>)>,
}

impl Armament {
    /// The link names seat `seat` fires, first the first.
    pub fn of_seat(&self, seat: u32) -> &[u32] {
        self.seats
            .iter()
            .find(|(s, _)| *s == seat)
            .map_or(&[], |(_, l)| l.as_slice())
    }

    /// Whether the weapons coupled to link `link`'s fire in turn: the
    /// chain's first record says it for all of it (0x823FA280). True too
    /// for a weapon coupled to none.
    pub fn in_turn(&self, link: u32) -> bool {
        let first = self.couplings.iter().find(|c| c.link == link);
        first.is_none_or(|c| c.in_turn)
    }

    /// The mounts fired as link `link`: it, then those its couplings chain
    /// after it, each once.
    pub fn group(&self, link: u32) -> Vec<Mount> {
        let mut names = vec![link];
        let mut at = link;
        while let Some(&Coupling { next, .. }) = self.couplings.iter().find(|c| c.link == at) {
            if names.contains(&next) {
                break;
            }
            names.push(next);
            at = next;
        }
        let mut out = Vec::new();
        for n in names {
            // A vehicle may list a mount twice (its base and full
            // templates' links): each hardpoint once.
            for m in self.mounts.iter().filter(|m| m.link == n) {
                if !out.contains(m) {
                    out.push(*m);
                }
            }
        }
        out
    }
}

/// A weapon a vehicle's rider fires.
#[derive(Clone, Debug, PartialEq)]
pub struct Mounted {
    /// The seat whose rider fires it (its `SeatLink` name hash), and its
    /// `Priority` there (0 the first: the fire button; 1 the next).
    pub seat: u32,
    pub priority: usize,
    pub weapon: WeaponSpec,
    /// The model nodes it fires from in turn (its link and those coupled
    /// after it), where the model has them.
    pub nodes: Vec<Option<usize>>,
}

impl Mounted {
    /// Seconds between its shots: its weapon's own ([`WeaponSpec::gap`])
    /// shared out among the hardpoints that take turns, so two pods fire
    /// twice as fast as one. From the 360 code: a chain's
    /// `RuntimeAlternatingFire` counts its weapons (0x823FA280), and after
    /// each shot waits the weapon's time between shots over that count
    /// (`Gun_ShotLoop` 0x82283A10).
    pub fn gap(&self) -> f32 {
        self.weapon.gap() / self.nodes.len().max(1) as f32
    }
}

/// What armament `arm` has each seat fire, on a model whose nodes' names
/// hash to `nodes`.
///
/// Weapons coupled to fire in turn are one entry with a node each. Those
/// coupled to fire together are an entry each, of the same seat and
/// priority, all fired at a pull. From the 360 code: each is a weapon of
/// its own, with its own clip and wait, and has the next one of its chain
/// (the runtime weapon's +0x64, from 0x823F8D90) fire as it does
/// (`Gun_ShotLoop` 0x82283A10).
pub fn mounted(arm: &Armament, arms: &Arms, nodes: &[u32]) -> Vec<Mounted> {
    let mut out = Vec::new();
    for (seat, links) in &arm.seats {
        for (priority, &link) in links.iter().enumerate() {
            let group = arm.group(link);
            let at_once = if arm.in_turn(link) { group.len() } else { 1 };
            for mounts in group.chunks(at_once.max(1)) {
                let Some(weapon) = arms.weapons.get(&mounts[0].weapon) else {
                    continue;
                };
                out.push(Mounted {
                    seat: *seat,
                    priority,
                    weapon: weapon.clone(),
                    nodes: mounts
                        .iter()
                        .map(|m| nodes.iter().position(|&h| h == m.hardpoint))
                        .collect(),
                });
            }
        }
    }
    out
}

/// What a vehicle's machine gun fires as ([`machine_gun`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MachineGun<'a> {
    /// A gun its template mounts: its own rate, round, flash and sound.
    Mounted(&'a WeaponSpec),
    /// Its template mounts weapons, none of them a gun for this: it has
    /// no such gun, and fires nothing.
    Unmounted,
    /// No template armament was read: the alpha's own gun stands in.
    StandIn,
}

/// What a vehicle armed with `armed` fires as its machine gun (beside a
/// tank's cannon, or a turret gun no seat's mount fires): the first
/// mount whose rounds are bullets ([`Flight::Round`]: the AMX-30's
/// `Mounted Heavy MG (Tank) (VZ)`). A vehicle whose armament mounts none
/// has no machine gun: the AMX-30 AA and the PGZ95 mount missiles and
/// their own gun, nothing beside it.
///
/// Provenance: the mounts are the template's (from samples); that a
/// template with no bullet gun has no machine gun to fire is inferred
/// from the mounts (the game's seat logic is not decoded).
pub fn machine_gun(armed: &[Mounted]) -> MachineGun<'_> {
    match armed.iter().find(|m| m.weapon.flight() == Flight::Round) {
        Some(m) => MachineGun::Mounted(&m.weapon),
        None if armed.is_empty() => MachineGun::StandIn,
        None => MachineGun::Unmounted,
    }
}

/// Whether the player's shots from mounted weapon `w` come out of its
/// clip, so that it runs dry and the HUD counts it down: any with an
/// `iClipSize`, launchers and missiles as well as guns (the AMX-30's
/// `Mounted Heavy MG (Tank) (VZ)`: 300, no reserve).
///
/// From the 360 code: every hand and vehicle weapon shares one shot loop
/// (`Gun_ShotLoop` 0x82283A10), which takes one round from the weapon's
/// clip a shot and fires only while one is left. A mounted one starts with
/// no spare clip (0x823F8D90), so in the player's hands it stays empty
/// until something refills it (0x82285AF8: an ammunition pickup taken by
/// the vehicle, `docs/fidelity/gaps/vehicle-launcher-ammo.md`).
pub fn counts_rounds(w: &WeaponSpec) -> bool {
    w.clip > 0
}

/// The weapon models a vehicle armed with `armed` carries at its
/// hardpoints: each model node and the weapon model drawn there, each
/// node once, in the order its seats list them.
///
/// From the template data: a vehicle's `PhysicalLink`ed weapon is an
/// object of its own whose template names its own model (the AMX-30's
/// `Mounted Heavy MG (Tank) (VZ)` names a 5-segment model, and the tank's
/// model has no geometry at or under that hardpoint). From the 360 code:
/// a link record gives the linked template, a hardpoint and a position
/// (`Comp_ReadSlow_PhysicalLink` 0x823E9000), and linked objects are
/// placed on their parent's posed bones (`LinkPlace_Children` 0x8225D6E8,
/// `LookAt_TargetXform` 0x8241E7C8), so a gun on a turret or ring turns
/// with it.
pub fn mount_models(armed: &[Mounted]) -> Vec<(usize, u32)> {
    let mut out: Vec<(usize, u32)> = Vec::new();
    for m in armed {
        let Some(model) = m.weapon.model else {
            continue;
        };
        for node in m.nodes.iter().flatten() {
            if !out.iter().any(|(n, _)| n == node) {
                out.push((*node, model));
            }
        }
    }
    out
}

/// Every weapon the database names.
#[derive(Clone, Debug, Default)]
pub struct Arms {
    pub weapons: HashMap<u32, WeaponSpec>,
    /// The homing weapons' lock cones, degrees, by weapon template
    /// (`HomingWeapon`'s third field: the Stinger's 10).
    pub lock_cones: HashMap<u32, f32>,
    pub throwables: HashMap<u32, Throwable>,
    /// By vehicle template.
    pub armaments: HashMap<u32, Armament>,
    /// Every template's `HomingTarget`, by template.
    pub homing_targets: Vec<HomingTarget>,
}

impl Arms {
    /// Template `name`'s homing signatures (ground, air), else the lowest
    /// id's of `model`'s templates that have them (as the vehicles' own
    /// tuning is found).
    pub fn signature_for(&self, name: &str, model: u32) -> Option<[f32; 2]> {
        homing_signature(&self.homing_targets, name, model)
    }

    /// The weapon template named `name`, whatever its case: of several so
    /// named, the lowest id's.
    pub fn named(&self, name: &str) -> Option<&WeaponSpec> {
        self.weapons
            .values()
            .filter(|w| w.name.eq_ignore_ascii_case(name))
            .min_by_key(|w| w.template)
    }

    /// The thrown weapon named `name`, whatever its case.
    pub fn thrown(&self, name: &str) -> Option<&Throwable> {
        self.throwables
            .values()
            .filter(|w| w.name.eq_ignore_ascii_case(name))
            .min_by_key(|w| w.template)
    }

    /// Every hand weapon's model (guns with an `Equipment`, and thrown
    /// weapons), and every gun's round's, each once, lowest first.
    pub fn hand_models(&self) -> Vec<u32> {
        let mut m: Vec<u32> = self
            .weapons
            .values()
            .filter(|w| w.class.is_some())
            .filter_map(|w| w.model)
            .chain(self.weapons.values().filter_map(|w| w.ammo.model))
            .chain(self.throwables.values().filter_map(|t| t.model))
            .chain(self.throwables.values().filter_map(|t| t.ammo.model))
            .chain(self.throwables.values().filter_map(|t| t.detonator_model))
            .collect();
        m.sort_unstable();
        m.dedup();
        m
    }

    /// Every model a vehicle's mounted weapons carry ([`mount_models`]),
    /// each once, lowest first.
    pub fn mounted_models(&self) -> Vec<u32> {
        let mut m: Vec<u32> = self
            .armaments
            .values()
            .flat_map(|a| a.mounts.iter())
            .filter_map(|mount| self.weapons.get(&mount.weapon)?.model)
            .collect();
        m.sort_unstable();
        m.dedup();
        m
    }
}

/// The components weapons are read from.
struct Parts<'a> {
    velocity: Table<'a>,
    physics: Table<'a>,
    key: Table<'a>,
    spawn: Table<'a>,
    timer: Table<'a>,
    trigger: Table<'a>,
    explosive: Table<'a>,
    homing: Table<'a>,
    sticky: Table<'a>,
    stimulus: Table<'a>,
    links: Table<'a>,
    models: HashMap<u32, u32>,
    noise: Table<'a>,
}

impl Parts<'_> {
    fn first(t: &Table<'_>, id: u32, field: u32) -> Option<u32> {
        t.word(t.of_template(id).first()?, field)
    }

    fn float(t: &Table<'_>, id: u32, field: u32) -> Option<f32> {
        t.float(t.of_template(id).first()?, field)
    }

    fn damage_key(&self, id: u32) -> Option<u32> {
        Self::first(&self.key, id, name_hash("DamageKey")).filter(|&k| k != 0)
    }

    /// Explosion template `id`'s own `Explosive`.
    fn own_blast(&self, id: u32) -> Option<Blast> {
        let f = |name: &str| Self::float(&self.explosive, id, name_hash(name));
        Some(Blast {
            template: id,
            radius: f("Radius")?,
            damage: f("Damage").unwrap_or(0.0),
            min_damage: f("MinDamage").unwrap_or(0.0),
            max_force: f("MaxForce").unwrap_or(0.0),
            key: self.damage_key(id),
            detail: Self::first(&self.explosive, id, name_hash("Detail")).unwrap_or(0),
            arc: f("Arc").unwrap_or(0.0),
            parts: None,
        })
    }

    /// Explosion template `id` as one blast: its own `Explosive` and those
    /// of the explosions it links (`PhysicalLink`: C4's primary 1 m blast
    /// links its secondary; the fuel-air rocket's has none of its own),
    /// the widest reach and hardest heart of them. A simplification: the
    /// game sets each off. It keeps the two apart beside it for the player
    /// ([`Blast::parts`]).
    fn blast(&self, id: u32) -> Option<Blast> {
        let linked = self
            .links
            .of_template(id)
            .iter()
            .filter_map(|r| self.links.word(r, LINK))
            .filter_map(|t| self.own_blast(t));
        Blast::joined(id, self.damage_key(id), self.own_blast(id), linked)
    }

    fn ammo(&self, id: u32) -> Ammo {
        let v = |name: &str| Self::float(&self.velocity, id, name_hash(name));
        let p = |field: u32| Self::float(&self.physics, id, field);
        let spawned = |t: &Table<'_>| Self::first(t, id, SPAWNS).filter(|&s| s != 0);
        let blast = spawned(&self.spawn).and_then(|s| self.blast(s));
        let timer = Self::float(&self.trigger, id, name_hash("time"))
            .filter(|&t| t > 0.0)
            .map(|t| (t, spawned(&self.timer)));
        let timer_blast = timer.and_then(|(_, then)| self.blast(then?));
        let homing = (|| {
            let r = *self.homing.of_template(id).first()?;
            Some((
                self.homing.float(r, TURN_SPEED)?,
                self.homing.float(r, MAX_ANGLE)?,
                self.homing.float(r, PROXIMITY).unwrap_or(0.0),
            ))
        })();
        Ammo {
            template: id,
            velocity: v("Velocity").unwrap_or(0.0),
            max_velocity: v("MaxVelocity").unwrap_or(0.0),
            human_boost: Self::float(&self.velocity, id, HUMAN_BOOST).unwrap_or(1.0),
            gravity: p(name_hash("GravityScale")).unwrap_or(0.0),
            damage: p(name_hash("Damage")).unwrap_or(0.0),
            damage_min: p(DAMAGE_MINIMUM).unwrap_or(0.0),
            falloff: (
                p(FALLOFF_NEAR).unwrap_or(0.0),
                p(FALLOFF_FAR).unwrap_or(0.0),
            ),
            dropoff: p(DAMAGE_DROPOFF).unwrap_or(1.0),
            hero: p(HERO_MULTIPLIER).filter(|m| *m > 0.0).unwrap_or(1.0),
            key: self.damage_key(id),
            blast,
            timer,
            timer_blast,
            homing,
            model: self.models.get(&id).copied().filter(|&m| m != 0),
            sticky: !self.sticky.of_template(id).is_empty(),
            noise: crate::ordnance::FlightNoise::of(&self.noise, id),
        }
    }
}

/// Reads every weapon, thrown weapon and vehicle armament.
pub fn read(db: &Layer<'_>) -> Arms {
    let names = db.names();
    let parts = Parts {
        velocity: Table::new(db, "ControllerVelocity"),
        physics: Table::new(db, "ProjectilePhysics"),
        key: Table::new(db, "DamageKey"),
        spawn: Table::new(db, "SpawnOnDeath"),
        timer: Table::new(db, "TimerResponse"),
        trigger: Table::new(db, "TriggerOnTimer"),
        explosive: Table::new(db, "Explosive"),
        homing: Table::new(db, "HomingProjectile"),
        sticky: Table::new(db, "Sticky"),
        noise: Table::new(db, "FlightNoise"),
        stimulus: Table::new(db, "Stimulus"),
        links: Table::new(db, "PhysicalLink"),
        models: db.hashes("ModelName"),
    };
    let base = Table::new(db, "WeaponProjectileBase");
    let thrown = Table::new(db, "WeaponThrown");
    let equipment = Table::new(db, "Equipment");
    let lock = Table::new(db, "HomingWeapon");
    let seeker_of = |id: u32| {
        let l = *lock.of_template(id).first()?;
        Some(Seeker {
            kind: lock.word(l, SEEK_KIND)?,
            min_signature: lock.float(l, SEEK_SIGNATURE).unwrap_or(0.0),
            cone: lock.float(l, SEEK_CONE)?,
            range: lock.float(l, LOCK_RANGE)?,
            lock_time: lock.float(l, name_hash("LockOnTime"))?,
        })
    };
    let target = Table::new(db, "HomingTarget");
    let pickup = Table::new(db, "Pickup");
    let scatter = Table::new(db, "WeaponScatter");
    let hint = Table::new(db, "WeaponHint");
    let effects = Table::new(db, "WeaponEffects");
    let sound = Table::new(db, "SoundEffect");
    let ui = Table::new(db, "WeaponUI");
    let camera = Table::new(db, "HumanCameraModifier");
    let scope = Table::new(db, "WeaponScope");
    // A field the record lacks takes the reader's default (0x823EF900):
    // 1, 7, 1, 2 and off.
    let scope_of = |id: u32| {
        scope.of_template(id).first()?;
        let f = |name: &str, or: f32| Parts::float(&scope, id, name_hash(name)).unwrap_or(or);
        Some(crate::binocular_camera::ZoomParams {
            min: f("MinZoomLevel", 1.0),
            max: f("MaxZoomLevel", 7.0),
            rate: f("ZoomMultiplier", 1.0),
            start: f("StartingZoom", 2.0),
            continuous: Parts::first(&scope, id, name_hash("bContinuous")).is_some_and(|w| w != 0),
        })
    };
    let assist_of = |id: u32| {
        let f = |name: &str| Parts::float(&camera, id, name_hash(name));
        Some(AimAssist {
            level: Parts::first(&camera, id, name_hash(ASSIST))?,
            close: [f(ASSIST_CLOSE[0])?, f(ASSIST_CLOSE[1])?],
            far: [f(ASSIST_FAR[0])?, f(ASSIST_FAR[1])?],
        })
    };
    let camera_of = |id: u32| {
        let f = |name: &str| Parts::float(&camera, id, name_hash(name)).filter(|v| *v > 0.0);
        Some(CameraFeel {
            fov: f("FOV")?,
            aim_fov: f("CrouchFov")?,
            look: [f("YawSpeed")?, f("PitchSpeed")?],
            aim_look: [f("CrouchYawSpeed")?, f("CrouchPitchSpeed")?],
        })
    };
    let name_of = |id: u32| names.get(&id).map_or(String::new(), |n| (*n).to_owned());
    let model_of = |id: u32| parts.models.get(&id).copied().filter(|&m| m != 0);
    let class_of = |id: u32| Parts::first(&equipment, id, CLASS).filter(|&c| c != 0);
    let clip_name_of = |id: u32| Parts::first(&equipment, id, CLIP_NAME).filter(|&c| c != 0);
    // An ammunition pickup's amount: its `Pickup` of type 1 refilling
    // `ammo`.
    let refill = |id: u32, ammo: u32| {
        pickup.of_template(id).iter().find_map(|r| {
            (pickup.word(r, name_hash("Type")) == Some(1)
                && pickup.word(r, PICKUP_REFILL) == Some(ammo))
            .then(|| pickup.word(r, PICKUP_AMOUNT))
            .flatten()
        })
    };

    let weapons = base
        .templates()
        .filter_map(|id| {
            let r = *base.of_template(id).first()?;
            let w = |name: &str| base.word(r, name_hash(name));
            let ammo_id = w("AmmoTemplate").filter(|&a| a != 0)?;
            let lock_on = (|| {
                let l = *lock.of_template(id).first()?;
                Some((
                    lock.float(l, name_hash("LockOnTime"))?,
                    lock.float(l, LOCK_RANGE).unwrap_or(0.0),
                ))
            })();
            Some((
                id,
                WeaponSpec {
                    template: id,
                    name: name_of(id),
                    model: model_of(id),
                    class: class_of(id),
                    clip_name: clip_name_of(id),
                    semi: w("FireType") == Some(1),
                    rate_of_fire: base.float(r, name_hash("RateOfFire")).unwrap_or(60.0),
                    aim_ai: base
                        .float(r, name_hash("MaxAimAngleAi"))
                        .unwrap_or(15.0)
                        .to_radians(),
                    clip: w("iClipSize").map_or(1, |c| c & 0xffff).max(1),
                    reserve_clips: w("MaxAmmoReserve").map_or(0, |c| c & 0xff),
                    pellets: w("iBulletsPerShot").map_or(1, |c| c & 0xff).max(1),
                    rounds_per_reload: w("iRoundsPerReload").map_or(0, |c| c & 0xff),
                    scatter: Parts::float(&scatter, id, SCATTER).unwrap_or(0.0),
                    ammo: parts.ammo(ammo_id),
                    lock_on,
                    seeker: seeker_of(id),
                    pickup: refill(id, ammo_id),
                    feel: Feel {
                        sound_bank: Parts::first(&sound, id, SOUND_BANK).filter(|&b| b != 0),
                        sound_set: Parts::first(&sound, id, name_hash("SoundSet"))
                            .filter(|&s| s != 0),
                        flash: Parts::first(&effects, id, name_hash("MuzzleFlashTemplate"))
                            .filter(|&f| f != 0),
                        flash_hardpoint: Parts::first(
                            &effects,
                            id,
                            name_hash("MuzzleFlashHardpoint"),
                        )
                        .filter(|&h| h != 0),
                        flash_blast: Parts::first(&effects, id, name_hash("MuzzleFlashTemplate"))
                            .filter(|&f| f != 0)
                            .and_then(|f| parts.own_blast(f)),
                        shell: Parts::first(&effects, id, SHELL).filter(|&s| s != 0),
                        shell_hardpoint: Parts::first(&effects, id, SHELL_HARDPOINT)
                            .filter(|&h| h != 0),
                        scatter: SCATTER_FIELDS
                            .map(|f| Parts::float(&scatter, id, f).unwrap_or(0.0)),
                    },
                    hint: FireHint::read(&hint, id),
                    ui: (|| {
                        Some(GunUi {
                            icon: Parts::first(&ui, id, name_hash("texture"))
                                .filter(|&t| t != 0)?,
                            reticle: Parts::first(&ui, id, UI_RETICLE).filter(|&t| t != 0)?,
                            crosshair: Parts::first(&ui, id, name_hash("bReticleCrosshair"))
                                .is_some_and(|c| c & 0xff != 0),
                            reticle_type: Parts::first(&ui, id, name_hash("ReticleType"))
                                .unwrap_or(0),
                            health_type: Parts::first(&ui, id, name_hash("ReticleHealthType"))
                                .unwrap_or(0),
                        })
                    })(),
                    assist: assist_of(id),
                    camera: camera_of(id),
                    scope: scope_of(id),
                },
            ))
        })
        .collect();

    let throwables = thrown
        .templates()
        .filter_map(|id| {
            let r = *thrown.of_template(id).first()?;
            let ammo_id = thrown
                .word(r, name_hash("AmmoTemplate"))
                .filter(|&a| a != 0)?;
            let ammo = parts.ammo(ammo_id);
            // A projectile that becomes another after its timer (the
            // proximity mine's planted mine) is planted, not set off.
            let planted = ammo
                .timer
                .and_then(|(_, then)| then)
                .filter(|&t| parts.own_blast(t).is_none() && parts.blast(t).is_none())
                .map(|t| {
                    let reach = Parts::float(&parts.stimulus, t, STIMULUS_REACH).unwrap_or(0.0);
                    (parts.ammo(t), reach)
                });
            let f = |field: u32| thrown.float(r, field).unwrap_or(0.0);
            Some((
                id,
                Throwable {
                    template: id,
                    name: name_of(id),
                    model: model_of(id),
                    ammo,
                    max: thrown.word(r, name_hash("MaxAmmoReserve")).unwrap_or(0) & 0xff,
                    speeds: THROW_SPEEDS.map(f),
                    pitches: RETICLE_PITCHES.map(f),
                    throw_angle: thrown.float(r, name_hash("ThrowAngle")).unwrap_or(0.0),
                    cook: thrown.word(r, name_hash("bCook")) == Some(1),
                    detonator: thrown
                        .word(r, name_hash("TriggerTemplate"))
                        .filter(|&d| d != 0),
                    detonator_model: thrown
                        .word(r, name_hash("TriggerTemplate"))
                        .filter(|&d| d != 0)
                        .and_then(model_of),
                    planted,
                    gravity_scale: thrown
                        .float(r, name_hash("GravityScale"))
                        .filter(|g| g.is_finite() && *g > 0.0)
                        .unwrap_or(DEFAULT_GRAVITY_SCALE),
                    icon: Parts::first(&ui, id, name_hash("texture")).filter(|&t| t != 0),
                },
            ))
        })
        .collect();

    let links = Table::new(db, "PhysicalLink");
    let couplings = Table::new(db, "WeaponCoupling");
    let seat_links = Table::new(db, "SeatLink");
    let controllers = Table::new(db, "ControllerWeapon");
    let armed: &HashMap<u32, WeaponSpec> = &weapons;
    let armaments = links
        .templates()
        .filter_map(|id| {
            let mounts: Vec<Mount> = links
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    let weapon = links.word(r, LINK)?;
                    armed.contains_key(&weapon).then_some(Mount {
                        link: links.word(r, name_hash("Name")).unwrap_or(0),
                        weapon,
                        hardpoint: links.word(r, name_hash("Hardpoint")).unwrap_or(0),
                    })
                })
                .collect();
            if mounts.is_empty() {
                return None;
            }
            let couplings = couplings_of(&couplings, id);
            let mut seats: Vec<(u32, Vec<u32>)> = Vec::new();
            for r in seat_links.of_template(id) {
                let (Some(seat), Some(name)) = (
                    seat_links.word(r, LINK),
                    seat_links.word(r, name_hash("Name")),
                ) else {
                    continue;
                };
                if seats.iter().any(|(s, _)| *s == name) {
                    continue;
                }
                let mut fired: Vec<(u32, u32)> = controllers
                    .of_template(seat)
                    .iter()
                    .filter_map(|c| {
                        Some((
                            controllers.word(c, name_hash("Priority")).unwrap_or(0),
                            controllers.word(c, SEAT_WEAPON)?,
                        ))
                    })
                    .collect();
                fired.sort_by_key(|&(p, _)| p);
                if !fired.is_empty() {
                    seats.push((name, fired.into_iter().map(|(_, l)| l).collect()));
                }
            }
            Some((
                id,
                Armament {
                    mounts,
                    couplings,
                    seats,
                },
            ))
        })
        .collect();

    let mut homing_targets: Vec<HomingTarget> = target
        .templates()
        .filter_map(|id| {
            let r = *target.of_template(id).first()?;
            Some(HomingTarget {
                template: id,
                name: name_of(id),
                model: model_of(id),
                signature: [
                    target.float(r, SIGNATURE_GROUND).unwrap_or(0.0),
                    target.float(r, SIGNATURE_AIR).unwrap_or(0.0),
                ],
            })
        })
        .collect();
    homing_targets.sort_by_key(|t| t.template);

    let lock_cones = lock
        .templates()
        .filter_map(|id| {
            let l = *lock.of_template(id).first()?;
            Some((id, lock.float(l, LOCK_CONE)?))
        })
        .collect();
    Arms {
        weapons,
        lock_cones,
        throwables,
        armaments,
        homing_targets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A vehicle's homing signatures are its own template's, else the
    // lowest template's of its model; only kinds 1 and 2 lock.
    // GurCon002: about 230 rounds at an M551's hatch gunner from 37 m all
    // met the hull, his body being put 1.07 to 1.55 m over a seat 0.0 m up
    // in a hull 2.2 m high. His clip has his upper node 2.78 m and his
    // pelvis 2.24 m over it (from samples).
    #[test]
    fn a_hatch_gunners_body_is_where_he_stands() {
        use m2_math::glam::{Mat4, Vec3};
        // The read one is the one its pose gives.
        let read = SeatedBody::of(
            Vec3::new(0.0159, 1.7453, -0.2428),
            Vec3::new(0.0159, 1.1744, -0.2428),
        );
        assert!((read.a - SeatedBody::READ.a).length() < 1e-4, "{read:?}");
        assert!((read.b - SeatedBody::READ.b).length() < 1e-4, "{read:?}");
        let gunner = SeatedBody::of(Vec3::new(-0.08, 2.78, 0.181), Vec3::new(0.0, 2.239, 0.0));
        let (a, seg, r) = gunner.at(Mat4::IDENTITY);
        let hull = 2.2;
        assert!(a.y > hull && a.y + r > hull + 0.7, "{a}");
        assert!((seg.y - (2.139 - 2.58)).abs() < 1e-3, "{seg}");
    }

    #[test]
    fn homing_signatures_by_name_then_model() {
        let t = |template, name: &str, model, signature| HomingTarget {
            template,
            name: name.to_owned(),
            model: Some(model),
            signature,
        };
        let targets = [
            t(5, "Helicopter", 9, [0.0, 1.0]),
            t(3, "Gunship", 9, [0.0, 2.0]),
            t(8, "CRX", 4, [1.0, 0.0]),
        ];
        assert_eq!(homing_signature(&targets, "crx", 1), Some([1.0, 0.0]));
        assert_eq!(homing_signature(&targets, "Other", 9), Some([0.0, 2.0]));
        assert_eq!(homing_signature(&targets, "Other", 2), None);
        let s = |kind| Seeker {
            kind,
            min_signature: 1.0,
            cone: 10.0,
            range: 400.0,
            lock_time: 2.0,
        };
        assert!(s(1).locks() && s(2).locks() && !s(3).locks() && !s(4).locks());
    }

    // An AI's fixed vehicle gun fires inside cos(MaxAimAngleAi) of its
    // nose (a quarter turn for 0); its turret's limits widen by that
    // angle's radians read as degrees (0x823F8D90, 0x822EF8C8).
    #[test]
    fn ai_vehicle_guns_fire_inside_their_cone_and_turret_margin() {
        let deg15 = 15f32.to_radians();
        assert!((ai_aim_cosine(deg15) - 0.965_926).abs() < 1e-5);
        assert_eq!(ai_aim_cosine(0.0), 0.0);
        assert!((ai_turret_margin(deg15) - 0.261_799f32.to_radians()).abs() < 1e-7);
        // A hand-held gun: its 15 degrees, or acos 0.98 (11.5) for 0.
        assert_eq!(ai_hand_arc(deg15), deg15);
        assert!((ai_hand_arc(0.0).to_degrees() - 11.48).abs() < 0.01);
    }

    #[test]
    fn aim_assist_picks_the_cameras_set() {
        // The fields' names hash as the survey found them (gap round 13).
        let found = [0xbcf5_4d6b, 0x4bba_9acc, 0x8b11_d32d, 0xee17_304a];
        for name in ASSIST_CLOSE.iter().chain(&ASSIST_FAR) {
            assert!(found.contains(&name_hash(name)), "{name}");
        }
        // The carbine's 0.65 close, 1.5 far: set 0. A machine pistol's 2
        // and 0: set 1.
        let carbine = AimAssist {
            level: 3,
            close: [0.65, 1.0],
            far: [1.5, 1.5],
        };
        assert_eq!(carbine.set(), 0);
        let pistol = AimAssist {
            level: 3,
            close: [2.0, 2.0],
            far: [0.0, 0.2],
        };
        assert_eq!(pistol.set(), 1);
    }

    // The fire control's burst and pause run from the close values at
    // `MinFireRange` to the far ones at `FireRange`; a -1 close value
    // keeps the far one; a single-shot weapon has no burst; no hint, 2 s
    // and 2 s (0x822F0098).
    #[test]
    fn the_fire_cycle_runs_from_close_to_far() {
        let h = FireHint {
            min_range: 10.0,
            range: 50.0,
            angle: 0,
            on: 1.0,
            off: 4.0,
            on_close: -1.0,
            off_close: 2.0,
            against: [0; 4],
            kinds: [1, 1],
            single: false,
        };
        assert_eq!(FireHint::cycle(Some(&h), 0.0), (1.0, 2.0));
        assert_eq!(FireHint::cycle(Some(&h), 30.0), (1.0, 3.0));
        assert_eq!(FireHint::cycle(Some(&h), 90.0), (1.0, 4.0));
        let h = FireHint {
            on_close: 3.0,
            single: true,
            ..h
        };
        assert_eq!(FireHint::cycle(Some(&h), 30.0), (0.0, 3.0));
        let h = FireHint { single: false, ..h };
        assert_eq!(FireHint::cycle(Some(&h), 30.0), (2.0, 3.0));
        assert_eq!(FireHint::cycle(None, 30.0), (2.0, 2.0));
    }

    // A cycle holds the trigger for its burst, lets go for its pause
    // (twice as long out of view, a fifth on a run), and a single-shot
    // weapon fires once a cycle (0x822B0578, 0x822F0098).
    #[test]
    fn a_fire_cycle_holds_then_lets_go() {
        let h = FireHint {
            min_range: 0.0,
            range: 100.0,
            angle: 0,
            on: 1.0,
            off: 2.0,
            on_close: -1.0,
            off_close: -1.0,
            against: [0; 4],
            kinds: [1, 1],
            single: false,
        };
        let held = |seen: bool, run: bool, h: &FireHint| {
            let mut c = FireCycle::default();
            let (mut hold, mut one) = (0, 0);
            for _ in 0..1200 {
                c.tick(0.01);
                match c.trigger(Some(h), 50.0, seen, run) {
                    Trigger::Hold => hold += 1,
                    Trigger::One => one += 1,
                    Trigger::Off => {}
                }
            }
            (hold, one)
        };
        // 12 s: four 3 s cycles, each 1 s held.
        let (hold, one) = held(true, false, &h);
        assert!((396..=404).contains(&hold) && one == 0, "{hold}");
        // Out of view: 5 s cycles.
        let (hold, _) = held(false, false, &h);
        assert!((240..=306).contains(&hold), "{hold}");
        // On a run: 1.4 s cycles.
        let (hold, _) = held(true, true, &h);
        assert!((800..=900).contains(&hold), "{hold}");
        let single = FireHint { single: true, ..h };
        assert_eq!(held(true, false, &single), (0, 6));
    }

    #[test]
    fn rounds_stray_evenly_over_the_round_cone() {
        // A 2-degree cone: no round more than 1 degree out, corners
        // included (the old square reached 1.41), and half of them
        // within 0.71 degrees (half the disc's area).
        let aim = Vec3::Z;
        let off = |a: f32, b: f32| {
            stray_in_cone(aim, 2.0, a, b)
                .angle_between(aim)
                .to_degrees()
        };
        let mut inside = 0;
        let n = 40;
        for i in 0..n {
            for j in 0..n {
                let (a, b) = (i as f32 / n as f32 - 0.5, j as f32 / n as f32 - 0.5);
                let d = off(a, b);
                assert!(d <= 1.0 + 1e-3, "{d}");
                inside += usize::from(d < 0.5f32.sqrt());
            }
        }
        let share = inside as f32 / (n * n) as f32;
        assert!((share - 0.5).abs() < 0.03, "{share}");
        // The corner pick: at the rim, not past it.
        assert!((off(0.4999, -0.5) - 1.0).abs() < 1e-2);
        // No cone: along the aim.
        assert_eq!(stray_in_cone(aim, 0.0, 0.3, 0.2), aim);
    }

    // The carbine's `WeaponScatter` as its template has it: 1, 0, 1, 1.5,
    // then `ScatterMin` 1, `ScatterMax` 2, `ScatterPerShot` 0.2.
    #[test]
    fn a_guns_cone_grows_per_shot_to_its_most_and_settles() {
        assert_eq!(SCATTER_FIELDS[4], name_hash("ScatterMin"));
        assert_eq!(SCATTER_FIELDS[5], name_hash("ScatterMax"));
        assert_eq!(SCATTER_FIELDS[6], name_hash("ScatterPerShot"));
        assert_eq!(SHELL_HARDPOINT, name_hash("ShellEjectHardpoint"));
        assert_eq!(SHELL, name_hash("ShellEjectTemplate"));
        // The carbine's (as read on a legally installed copy).
        assert_eq!(name_hash("hp_shelleject"), 0x3d10_6439);
        let carbine = Feel {
            scatter: [1.0, 0.0, 1.0, 1.5, 1.0, 2.0, 0.2],
            ..Feel::default()
        };
        let mut bloom = Bloom::default();
        assert_eq!(carbine.cone(bloom.added), 1.0);
        // Held at 562 a minute (0.107 s a round): each round adds 0.2, the
        // held settle takes 0.2 / 0.107 x 0.5 a second back: 0.1 a round.
        let gap = 60.0 / 562.0;
        for _ in 0..3 {
            bloom.shot(&carbine);
            bloom.settle(&carbine, gap, gap, true, false);
        }
        assert!((carbine.cone(bloom.added) - 1.3).abs() < 1e-4);
        for _ in 0..30 {
            bloom.shot(&carbine);
            bloom.settle(&carbine, gap, gap, true, false);
        }
        assert!((carbine.cone(bloom.added) - 2.0).abs() < 1e-4);
        // Let go: it falls at 0.2 / 0.107 x 2 = 3.75 a second, at once.
        bloom.settle(&carbine, 0.1, gap, false, false);
        assert!((carbine.cone(bloom.added) - 1.625).abs() < 1e-3);
        bloom.settle(&carbine, 1.0, gap, false, false);
        assert_eq!(carbine.cone(bloom.added), 1.0);
        // Aiming, its cone is held within the aim mode's 1 to 1.5.
        for _ in 0..30 {
            bloom.shot(&carbine);
        }
        bloom.settle(&carbine, 0.0, gap, true, true);
        assert!((carbine.cone(bloom.added) - 1.5).abs() < 1e-5);
        // The sniper rifle: dead on first, 1 more a shot, at most 3.
        let sniper = Feel {
            scatter: [0.1, 0.0, 0.0, 2.0, 0.0, 3.0, 1.0],
            ..Feel::default()
        };
        let mut bloom = Bloom::default();
        assert_eq!(sniper.cone(bloom.added), 0.0);
        bloom.shot(&sniper);
        assert_eq!(sniper.cone(bloom.added), 1.0);
    }

    // Her rounds tilt off the aim by pow(u, CenterBias + 1) of the whole
    // cone (0x822838B0).
    #[test]
    fn her_rounds_stray_as_the_360_draws_them_in() {
        let aim = Vec3::Z;
        let off = |bias: f32, a: f32| {
            stray_360(aim, 2.0, bias, a, 0.1)
                .angle_between(aim)
                .to_degrees()
        };
        // The rim: the whole cone, 2 degrees, not half of it.
        assert!((off(0.0, 0.4999) - 2.0).abs() < 1e-2);
        // Halfway: 1 degree with no bias, 0.5 with the default 1.
        assert!((off(0.0, 0.0) - 1.0).abs() < 1e-3);
        assert!((off(1.0, 0.0) - 0.5).abs() < 1e-3);
        assert_eq!(stray_360(aim, 0.0, 1.0, 0.3, 0.2), aim);
        assert_eq!(SCATTER_FIELDS[1], name_hash("CenterBias"));
        assert_eq!(SCATTER_FIELDS[2], name_hash("ScatterAimModeMin"));
        assert_eq!(SCATTER_FIELDS[3], name_hash("ScatterAimModeMax"));
    }

    // The gun banks' names hash to the banks the templates' `SoundEffect`
    // name (read on a legally installed copy: the carbine's `50333181`,
    // the pistol's `4a1f94d0`, the shotgun's `08e43a91`), and the flash
    // field to its key.
    #[test]
    fn gun_banks_hash_to_the_templates_banks() {
        assert_eq!(name_hash("wpn_combatrifle"), 0x5033_3181);
        assert_eq!(name_hash("wpn_pistol"), 0x4a1f_94d0);
        assert_eq!(name_hash("wpn_shotgun"), 0x08e4_3a91);
        assert!(GUN_BANKS.contains(&"wpn_combatrifle"));
        assert_eq!(name_hash("MuzzleFlashTemplate"), 0x87ac_b4be);
    }

    // The names that hash to the weapon fields' keys (survey `arsenal`
    // and the weapons thread's brute force).
    #[test]
    fn the_names_hash_to_the_fields_keys() {
        for (name, key) in [
            ("DamageMinimum", DAMAGE_MINIMUM),
            ("HeroMultiplier", HERO_MULTIPLIER),
            ("HumanBoost", HUMAN_BOOST),
            ("TurnSpeed", TURN_SPEED),
            ("MaxAngle", MAX_ANGLE),
            ("ReticlePitchMiddle", RETICLE_PITCHES[1]),
            ("TriggerTemplate", 0xcb06_b821),
            ("bCook", 0xce01_7ad9),
            ("ThrowAngle", 0xd2b5_7e44),
        ] {
            assert_eq!(name_hash(name), key, "{name}");
        }
    }

    fn ammo(damage: f32, min: f32, falloff: (f32, f32)) -> Ammo {
        Ammo {
            template: 1,
            velocity: 42.5,
            max_velocity: 300.0,
            human_boost: 8.0,
            gravity: 0.0,
            damage,
            damage_min: min,
            falloff,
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
        }
    }

    fn mount(template: u32, ammo: Ammo, homing: bool) -> Mounted {
        Mounted {
            seat: 1,
            priority: 0,
            weapon: WeaponSpec {
                template,
                name: format!("gun {template}"),
                model: None,
                class: None,
                clip_name: None,
                semi: false,
                rate_of_fire: 400.0,
                aim_ai: 15f32.to_radians(),
                clip: 100,
                reserve_clips: 0,
                pellets: 1,
                rounds_per_reload: 0,
                scatter: 0.0,
                ammo,
                lock_on: homing.then_some((1.0, 500.0)),
                seeker: None,
                pickup: None,
                feel: Default::default(),
                hint: None,
                ui: None,
                assist: None,
                camera: None,
                scope: None,
            },
            nodes: vec![Some(0)],
        }
    }

    /// An explosion linking its fragments keeps both blasts, each of its own
    /// kind, and joins them as it did; one with no link, or with no
    /// `Explosive` of its own, has no two to keep.
    #[test]
    fn a_linked_blast_is_kept_apart_from_its_own() {
        let blast = |template, radius, damage, min_damage, key: &str| Blast {
            template,
            radius,
            damage,
            min_damage,
            max_force: 250.0,
            key: Some(name_hash(key)),
            detail: 0,
            arc: 0.0,
            parts: None,
        };
        let main = blast(7, 5.0, 160.0, 50.0, "Explosion");
        let frags = blast(8, 12.0, 200.0, 40.0, "Bullet");
        let joined = |own, linked: &[Blast]| {
            Blast::joined(7, main.key, own, linked.iter().copied()).expect("a blast")
        };
        let both = joined(Some(main), &[frags]);
        assert_eq!(both.parts, Some([main.part(), frags.part()]));
        assert_eq!(both.apart(), [main.part(), frags.part()]);
        assert_eq!(
            Blast {
                parts: None,
                ..both
            },
            Blast {
                template: 7,
                key: main.key,
                ..frags
            },
            "joined as before"
        );
        assert_eq!(joined(Some(main), &[]), main);
        assert_eq!(main.apart(), [main.part()]);
        assert_eq!(joined(None, &[frags]).parts, None);
        assert!(Blast::joined(7, None, None, std::iter::empty()).is_none());
    }

    // The AMX-30: a heavy MG beside its gun; the PGZ95: its own bursting
    // gun and missiles, no machine gun.
    #[test]
    fn a_vehicles_machine_gun_is_its_mounted_bullet_gun_or_none() {
        let blast = Blast {
            template: 9,
            radius: 2.0,
            damage: 40.0,
            min_damage: 0.0,
            max_force: 0.0,
            key: None,
            detail: 0,
            arc: 0.0,
            parts: None,
        };
        let shell = Ammo {
            blast: Some(blast),
            ..ammo(40.0, 40.0, (0.0, 0.0))
        };
        let bullet = mount(1, ammo(6.0, 3.0, (15.0, 50.0)), false);
        let cannon = mount(2, shell, false);
        let missile = mount(3, ammo(100.0, 100.0, (0.0, 0.0)), true);

        let armed = [cannon.clone(), bullet.clone()];
        assert_eq!(machine_gun(&armed), MachineGun::Mounted(&bullet.weapon));
        assert_eq!(machine_gun(&[cannon, missile]), MachineGun::Unmounted);
        assert_eq!(machine_gun(&[]), MachineGun::StandIn);
    }

    // Every mounted weapon with a clip counts its rounds (0x82283A10): the
    // AMX-30's cupola gun, a missile pod, a cannon; one without doesn't.
    #[test]
    fn her_mounted_weapons_with_a_clip_count_their_rounds() {
        let mut mg = mount(1, ammo(6.0, 3.0, (15.0, 50.0)), false).weapon;
        mg.clip = 300;
        assert!(counts_rounds(&mg));
        let endless = WeaponSpec {
            clip: 0,
            ..mg.clone()
        };
        assert!(!counts_rounds(&endless));
        let missile = mount(3, ammo(100.0, 100.0, (0.0, 0.0)), true).weapon;
        assert!(counts_rounds(&missile));
        let shell = Ammo {
            blast: Some(Blast {
                template: 9,
                radius: 2.0,
                damage: 40.0,
                min_damage: 0.0,
                max_force: 0.0,
                key: None,
                detail: 0,
                arc: 0.0,
                parts: None,
            }),
            ..ammo(40.0, 40.0, (0.0, 0.0))
        };
        assert!(counts_rounds(&mount(2, shell, false).weapon));
    }

    // A weapon with a model is drawn at each hardpoint node it fires from,
    // each node once (a second seat listing the same gun adds none); one
    // without a model, or whose node the vehicle's model lacks, adds none.
    #[test]
    fn a_vehicles_weapon_models_stand_at_their_hardpoints() {
        let mut gun = mount(1, ammo(6.0, 3.0, (15.0, 50.0)), false);
        gun.weapon.model = Some(0xbb03_4506);
        gun.nodes = vec![Some(94)];
        let mut again = gun.clone();
        again.seat = 2;
        let mut pods = mount(2, ammo(6.0, 3.0, (15.0, 50.0)), false);
        pods.weapon.model = Some(0x1234);
        pods.nodes = vec![Some(10), None, Some(12)];
        let bare = mount(3, ammo(6.0, 3.0, (15.0, 50.0)), false);
        assert_eq!(
            mount_models(&[gun, again, bare, pods]),
            vec![(94, 0xbb03_4506), (10, 0x1234), (12, 0x1234)]
        );
        assert!(mount_models(&[]).is_empty());
    }

    // The carbine round (360 code): 6 out to 15 m, 0.1 less a metre past
    // it, 4.5 at 30 m and its minimum 3 from 45 m; 340 m/s from her
    // hands, under its 300 m/s most. A round whose dropoff is 0 keeps its
    // damage.
    #[test]
    fn a_round_falls_off_per_metre_and_flies_at_its_human_speed() {
        assert_eq!(
            [DAMAGE_DROPOFF, DAMAGE_MINIMUM, FALLOFF_NEAR, FALLOFF_FAR],
            [
                "DamageDropoff",
                "DamageMinimum",
                "DamageDropoffStart",
                "DamageDropoffStop"
            ]
            .map(name_hash)
        );
        let a = Ammo {
            dropoff: 0.1,
            ..ammo(6.0, 3.0, (15.0, 50.0))
        };
        assert_eq!(a.damage_at(10.0), 6.0);
        assert!((a.damage_at(30.0) - 4.5).abs() < 1e-4);
        assert!((a.damage_at(40.0) - 3.5).abs() < 1e-4);
        assert_eq!(a.damage_at(60.0), 3.0);
        // The drop stops `DamageDropoffStop` metres past its start.
        let long = Ammo {
            dropoff: 0.1,
            ..ammo(60.0, 0.0, (10.0, 50.0))
        };
        assert!((long.damage_at(100.0) - 55.0).abs() < 1e-4);
        let shell = ammo(100.0, 50.0, (25.0, 300.0));
        assert_eq!(shell.damage_at(300.0), 50.0);
        let sniper = Ammo {
            dropoff: 0.0,
            ..ammo(60.0, 15.0, (50.0, 100.0))
        };
        assert_eq!(sniper.damage_at(100.0), 60.0);
        assert_eq!(a.human_speed(), 340.0);
        // A soldier's: its `Velocity` alone.
        assert_eq!(launch_speed(36.0, 8.0, true), 288.0);
        assert_eq!(launch_speed(36.0, 8.0, false), 36.0);
    }

    // Hit_IsHeadshot (0x8228BB90): a line passing within about 0.16 m of
    // the head node.
    #[test]
    fn a_round_past_the_head_node_is_a_headshot() {
        let head = Vec3::new(0.0, 1.7, 10.0);
        let dir = Vec3::Z;
        // Struck at the face, the head 0.1 m behind: on its line.
        assert!(headshot(Vec3::new(0.0, 1.7, 9.9), dir, head));
        // 0.15 m off the line, 1 m before the head: within reach.
        assert!(headshot(Vec3::new(0.0, 1.55, 9.0), dir, head));
        // 0.17 m off: not.
        assert!(!headshot(Vec3::new(0.0, 1.53, 9.0), dir, head));
        // Struck in the chest, half a metre under: not.
        assert!(!headshot(Vec3::new(0.0, 1.2, 9.9), dir, head));
        // The head behind the round's way: not.
        assert!(!headshot(Vec3::new(0.0, 1.7, 10.5), dir, head));
        assert_eq!((HEADSHOT_SCALE, HEAD_NODE), (1000.0, 0x705c_4508));
    }

    // The 360's cooldown carries: a 600-a-minute gun (0.1 s) held at
    // 30 fps fires its 100 rounds in 10 s, as at 60 fps, two in some
    // frames; the frame cap of the old wait (a shot a frame at most, the
    // wait set to the gap) gave it 75 at 30 fps.
    #[test]
    fn a_held_gun_keeps_its_rate_at_any_frame_rate() {
        let count = |fps: f32, auto: bool| {
            let (dt, mut left, mut n, mut first) = (1.0 / fps, 0.0f32, 0usize, true);
            for _ in 0..(10.0 * fps) as usize {
                left = gun_cool(left, dt, true);
                let shots = gun_shots(&mut left, 0.1, 1000, first, auto);
                if !shots.is_empty() {
                    first = false;
                }
                n += shots.len();
            }
            n
        };
        assert_eq!(count(60.0, true), 100);
        assert_eq!(count(30.0, true), 100);
        assert_eq!(count(24.0, true), 100);
        // A semi-automatic gun fires one a frame at most.
        assert_eq!(count(5.0, false), 50);
        // Late shots start further along.
        let mut left = -0.25;
        let late = gun_shots(&mut left, 0.1, 10, false, true);
        assert_eq!(late.len(), 3);
        assert!((late[0] - 0.25).abs() < 1e-6 && (late[2] - 0.05).abs() < 1e-6);
        // A new pull starts from 0; the trigger up stops it at 0; the clip
        // runs out.
        let mut left = -0.25;
        assert_eq!(gun_shots(&mut left, 0.1, 10, true, true), vec![0.0]);
        assert_eq!(gun_cool(-0.3, 0.1, false), 0.0);
        let mut left = -1.0;
        assert_eq!(gun_shots(&mut left, 0.1, 2, false, true).len(), 2);
        let mut left = 0.05;
        assert!(gun_shots(&mut left, 0.1, 2, false, true).is_empty());
    }

    // Rifle rounds go on into cars; heavy rounds into cars and armour;
    // rockets and anything into a tank's `Tank` row don't.
    #[test]
    fn rounds_go_on_into_cars() {
        let k = name_hash;
        assert!(goes_into_vehicle(k("Bullet"), k("Car")));
        assert!(!goes_into_vehicle(k("Bullet"), k("Armor")));
        assert!(goes_into_vehicle(k("BulletLarge"), k("Car")));
        assert!(goes_into_vehicle(k("BulletLarge"), k("Armor")));
        assert!(!goes_into_vehicle(k("Rocket"), k("Car")));
        assert!(!goes_into_vehicle(k("Bullet"), k("Tank")));
        assert_eq!(INTO_VEHICLE_REACH, 2.0);
    }

    // The grenade's throw: 9 m/s at -45 degrees, 13 level, 16 at 45,
    // eased between (360 code: smoothstep; a quarter of the way up from
    // level it is 13.47, where the straight line read before gave 13.75).
    #[test]
    fn a_throw_is_faster_the_higher_she_aims() {
        let t = Throwable {
            template: 1,
            name: "Grenade".into(),
            model: None,
            ammo: ammo(0.0, 0.0, (0.0, 0.0)),
            max: 9,
            speeds: [9.0, 13.0, 16.0],
            pitches: [-45.0, 0.0, 45.0],
            throw_angle: 20.0,
            cook: true,
            detonator: None,
            detonator_model: None,
            planted: None,
            gravity_scale: DEFAULT_GRAVITY_SCALE,
            icon: None,
        };
        assert_eq!(t.speed_at(-90.0), 9.0);
        assert_eq!(t.speed_at(0.0), 13.0);
        assert!((t.speed_at(11.25) - (13.0 + 3.0 * 0.15625)).abs() < 1e-4);
        assert!((t.speed_at(22.5) - 14.5).abs() < 1e-4);
        assert!((t.speed_at(-22.5) - 11.0).abs() < 1e-4);
        assert_eq!(t.speed_at(60.0), 16.0);
        // Its pitch: the aim plus `ThrowAngle` (20), held to 90.
        assert_eq!(t.launch_pitch(10.0), 30.0);
        assert_eq!(t.launch_pitch(85.0), 90.0);
    }

    // `WeaponHint`'s names hash to the fields the database lists, in
    // order after the four leading words (gap round 13).
    #[test]
    fn weapon_hint_names_hash_as_listed() {
        let listed = [
            ("MinFireRange", 0x67a3_cde6),
            ("FireRange", 0x12b4_9564),
            ("FireAngle", 0x8d62_0c3a),
            ("BurstOnLength", 0xee64_1a7e),
            ("BurstOffLength", 0xb5ef_5ea8),
            ("ChargeTime", 0x2d59_5f06),
            ("BurstOnCloseLength", 0x169f_a172),
            ("BurstOffCloseLength", 0x6a2c_0fb4),
        ];
        for (name, hash) in listed {
            assert_eq!(name_hash(name), hash, "{name}");
        }
        // And `WeaponScatter`'s first field.
        assert_eq!(SCATTER_FIELDS[0], name_hash("LowSkillScatter"));
    }

    // The armour ratings' names hash as the fields of `WeaponHint`'s word
    // at 8 (bits 0, 2, 4 and 6).
    #[test]
    fn the_armour_ratings_are_named() {
        assert_eq!(
            AGAINST.map(name_hash),
            [0xa421_1ea4, 0x1e14_e116, 0xccdc_6fc3, 0x3fc0_56f3]
        );
        assert_eq!(name_hash("SingleShotWeapon"), 0xdfd7_d1dd);
    }

    // The carbine's and the minigun's bursts (their `WeaponHint`s).
    #[test]
    fn bursts_follow_the_hint() {
        let carbine = FireHint {
            min_range: 1.0,
            range: 70.0,
            angle: 0,
            on: 0.3,
            off: 4.5,
            on_close: -1.0,
            off_close: 0.75,
            against: [3, 1, 0, 0],
            kinds: [3, 1],
            single: false,
        };
        let gap = 60.0 / 562.0;
        // 0.3 s at 562 a minute: rounds at 0, 0.107 and 0.214 s.
        assert_eq!(carbine.rounds(gap, false), 3);
        // Close in, the far burst (-1) with the close pause.
        assert_eq!(carbine.burst(true), (0.3, 0.75));
        assert_eq!(carbine.rounds(gap, true), 3);
        let share = carbine.firing_share(gap, false);
        assert!((share - 0.32 / 4.82).abs() < 0.01, "{share}");
        // A 0 s burst is a single round; the pistol's 0 s pause fires at
        // its rate.
        let pistol = FireHint {
            on: 0.0,
            off: 0.0,
            ..carbine
        };
        assert_eq!(pistol.rounds(0.4, false), 1);
        assert_eq!(pistol.firing_share(0.4, false), 1.0);
        let minigun = FireHint {
            on: 3.0,
            off: 4.0,
            ..carbine
        };
        assert_eq!(minigun.rounds(60.0 / 900.0, false), 46);
    }

    fn couple(link: u32, next: u32) -> Coupling {
        Coupling {
            link,
            next,
            in_turn: true,
        }
    }

    // The record as the 360 reads it (0x823F1418): two link names and the
    // enum of `LinkedFire` 0 and `AlternateFire` 1 (0x82283A10).
    #[test]
    fn a_coupling_record_says_whether_its_weapons_take_turns() {
        use m2_assets::layer::{Component, Field};
        let fields = ["PrimaryWeaponName", "SlaveWeaponName", "Type"];
        let words = [1u32, 9, 1, 2, 1, 1, 9, 3, 4, 0];
        let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let c = Component {
            name: "WeaponCoupling",
            hash: name_hash("WeaponCoupling"),
            version: 1,
            count: 2,
            flags: 0,
            record_size: 12,
            fields: (fields.iter().enumerate())
                .map(|(i, name)| Field {
                    ty: 5,
                    name_hash: name_hash(name),
                    unk_0x08: 0,
                    offset: 4 * i as u16,
                    bit_shift: 0,
                    bit_width: 0,
                })
                .collect(),
            data: &data,
            grouped: true,
        };
        let linked = Coupling {
            in_turn: false,
            ..couple(3, 4)
        };
        assert_eq!(couplings_of(&Table::of(&c), 9), [couple(1, 2), linked]);
    }

    // A rocket pod chain: each pod once, in the coupling's order.
    #[test]
    fn coupled_mounts_fire_in_turn() {
        let m = |link, hp| Mount {
            link,
            weapon: 7,
            hardpoint: hp,
        };
        let a = Armament {
            mounts: vec![m(1, 10), m(2, 20), m(3, 30), m(1, 10), m(9, 90)],
            couplings: vec![couple(1, 2), couple(2, 3), couple(3, 1)],
            seats: vec![(5, vec![1, 9])],
        };
        let g: Vec<u32> = a.group(1).iter().map(|m| m.hardpoint).collect();
        assert_eq!(g, vec![10, 20, 30]);
        assert_eq!(a.of_seat(5), &[1, 9]);
        assert!(a.of_seat(6).is_empty());
        // Placed on a model with nodes named 10 and 30 (none 20): the pods
        // fire from those, the seat's second weapon has no template.
        let spec = WeaponSpec {
            template: 7,
            name: "Rocket Pod".into(),
            model: None,
            class: None,
            clip_name: None,
            semi: false,
            rate_of_fire: 120.0,
            aim_ai: 15f32.to_radians(),
            clip: 8,
            reserve_clips: 0,
            pellets: 1,
            rounds_per_reload: 0,
            scatter: 0.0,
            ammo: ammo(50.0, 50.0, (0.0, 0.0)),
            lock_on: None,
            seeker: None,
            pickup: None,
            feel: Default::default(),
            hint: None,
            ui: None,
            assist: None,
            camera: None,
            scope: None,
        };
        let arms = Arms {
            weapons: HashMap::from([(7, spec)]),
            ..Arms::default()
        };
        let m = mounted(&a, &arms, &[30, 99, 10]);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].seat, m[0].priority), (5, 0));
        assert_eq!(m[0].nodes, vec![Some(2), None, Some(0)]);
        assert_eq!(m[1].nodes, vec![None]);
        // Three pods of 8 fired in turn hold 24 rounds between them, and
        // fire three times as fast as one, 0.5 s between its own shots
        // (0x823FA280, 0x82283A10).
        assert_eq!(AiClip::size(&m[0]), 24);
        assert!((m[0].gap() - 0.5 / 3.0).abs() < 1e-6);
        assert_eq!(m[1].gap(), 0.5);
        // The same three coupled to fire together (the first record's
        // `Type` says it): a weapon each, its own clip at its own rate.
        let mut together = a.clone();
        together.couplings[0].in_turn = false;
        let m = mounted(&together, &arms, &[30, 99, 10]);
        let seats: Vec<_> = m.iter().map(|m| (m.seat, m.priority)).collect();
        assert_eq!(seats, [(5, 0), (5, 0), (5, 0), (5, 1)]);
        let nodes: Vec<_> = m.iter().map(|m| m.nodes.as_slice()).collect();
        assert_eq!(nodes, [[Some(2)], [None], [Some(0)], [None]]);
        assert!(m.iter().all(|m| AiClip::size(m) == 8 && m.gap() == 0.5));
    }

    #[test]
    fn ai_clips_empty_and_reload() {
        // A pilot's pod of 7 held for 10 rounds' worth: 7 go, then none
        // until the trigger is let go, which fills it.
        let mut p = AiClip::default();
        let fired = (0..10)
            .filter(|_| {
                let ok = p.can_fire(7);
                if ok {
                    p.shot(7);
                }
                ok
            })
            .count();
        assert_eq!(fired, 7);
        assert_eq!(p.rounds(7), 0);
        p.pilot_off(7);
        assert_eq!(p.rounds(7), 7);
        // A gunner with an empty clip: the frame his timer has run out he
        // reloads and fires nothing, then may fire; he cannot ask again
        // for 0.5 s.
        let mut g = AiClip {
            left: Some(1),
            wait: 0.0,
        };
        assert!(g.gunner_empty(3));
        g.shot(3);
        g.tick(1.0 / 60.0);
        assert!(!g.gunner_empty(3));
        assert_eq!((g.rounds(3), g.wait), (3, AiClip::GUNNER_WAIT));
        assert!(g.gunner_empty(3));
        g.left = Some(0);
        g.tick(0.25);
        assert!(!g.gunner_empty(3));
        assert_eq!(g.rounds(3), 0);
        g.tick(0.3);
        assert!(!g.gunner_empty(3));
        assert_eq!(g.rounds(3), 3);
    }

    // 0x822BFAC0 / 0x822BFD90: how badly a soldier aims.
    #[test]
    fn a_soldiers_miss_grows_as_his_accuracy_lacks_and_her_back_is_turned() {
        // Perfect, her facing him: no miss.
        assert_eq!(AimWander::miss(1.0, 0.8, -1.0), (0.0, 0.0));
        // A VZ soldier (0.4) with her side on: a = 0.42, k = 0.4.
        let (s, k) = AimWander::miss(0.4, 0.8, 0.0);
        assert!((k - 0.4).abs() < 1e-6);
        assert!((s - (0.58 * 0.4 + 0.42)).abs() < 1e-6);
        // Her back to him: the honourable miss by more.
        assert!(AimWander::miss(0.4, 0.8, 1.0).0 > s);
        assert_eq!(
            AimWander::miss(0.4, 0.0, 1.0).0,
            AimWander::miss(0.4, 0.0, -1.0).0
        );
    }

    // 0x822BFCA8: the point he aims for.
    #[test]
    fn his_aim_point_is_picked_above_and_out_by_his_miss() {
        let (s, k) = (0.652, 0.4);
        // With both picks 0: straight up, out r / 2.4.
        let g = AimWander::goal(s, k, 0.0, 0.0);
        assert!(g[0].abs() < 1e-6);
        assert!((g[1] - (14.0 * k + 1.0) * s / 2.4).abs() < 1e-5);
        // A pick of 1 turns it 0.3 pi to the side, out further (the
        // divisor falls with the sine).
        let side = AimWander::goal(s, k, 1.0, 0.0);
        let turn = side[0].atan2(side[1]).abs();
        assert!((turn - 0.3 * std::f32::consts::PI).abs() < 1e-4, "{turn}");
        assert!(side[0].hypot(side[1]) > g[1]);
    }

    // 0x822BFFC0: the spring, its 5 m/s, and the scale by range.
    #[test]
    fn his_aim_springs_to_the_point_then_picks_again() {
        let mut w = AimWander::default();
        let (s, k) = AimWander::miss(0.4, 0.8, 0.0);
        let goal = AimWander::goal(s, k, 0.0, 0.0);
        let mut picks = 0;
        let dt = 1.0 / 30.0;
        let mut fastest = 0.0f32;
        let mut before = w.at;
        for _ in 0..600 {
            w.step(s, k, dt, || {
                picks += 1;
                0.0
            });
            let moved = (w.at[0] - before[0]).hypot(w.at[1] - before[1]) / dt;
            fastest = fastest.max(moved);
            before = w.at;
            if picks > 2 {
                break;
            }
        }
        assert!(picks > 2, "reached its point and picked again");
        assert!(fastest <= 5.0 + 1e-3, "{fastest}");
        assert!(w.at[1] > 0.5 * goal[1]);
        // Within 2 m none of it; at 21 m half; from 40 m all.
        let w = AimWander {
            at: [0.0, 1.0],
            ..AimWander::default()
        };
        let her = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(w.aim(Vec3::new(0.0, 1.0, -1.5), her), her);
        let mid = w.aim(Vec3::new(0.0, 1.0, -21.0), her);
        assert!((mid.y - 1.5).abs() < 1e-4, "{mid}");
        let far = w.aim(Vec3::new(0.0, 1.0, -80.0), her);
        assert!((far.y - 2.0).abs() < 1e-4, "{far}");
    }

    #[test]
    fn normal_picks_are_normal() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut pick = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let n = 20_000;
        let xs: Vec<f32> = (0..n).map(|_| normal_pick(&mut pick)).collect();
        let mean = xs.iter().sum::<f32>() / n as f32;
        let var = xs.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n as f32;
        assert!(
            mean.abs() < 0.03 && (var - 1.0).abs() < 0.05,
            "{mean} {var}"
        );
    }
}
