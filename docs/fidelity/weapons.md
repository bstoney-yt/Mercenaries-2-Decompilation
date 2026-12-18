# Weapons: the fire cycle, the rounds' flight and what a hit does

This page covers how a gun fires in the 360 program and what happens to
its rounds:

- the fire cycle: rate, clip, reload, semi-automatic guns;
- the round: spawn, speed, flight and hit test (there is no hitscan);
- a hit: the damage with its drop over range, headshots, rounds that go on
  into a car, the push on what was struck;
- what is already mapped elsewhere: damage to health, blasts, homing,
  scatter.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `weapons-2026-12-01`).

The port's versions are `m2-engine` `weapons.rs`, `durability.rs` and
`homing.rs`, and `m2-alpha` `combat.rs`.

## Summary

- **The gun keeps a cooldown that carries.** Each shot adds the time
  between shots (60 / `RateOfFire`) to the cooldown, and an automatic gun
  keeps firing in the same frame while the cooldown is at or under 0. A
  fast gun therefore fires at its full rate at any frame rate, and fires
  several rounds in one frame when it must. The port sets its wait to the
  gap instead, so it fires at most once a frame and rounds its rate up to
  whole frames.
- **Every round is a flying object.** The 360 has no hitscan. A round
  leaves at `Velocity` x `HumanBoost` when the player fires it, starts as
  far along as the time the shot overshot, and is tested for hits every
  step along the line it flew. The port flies her rounds (row 43) and
  soldiers' hand-gun rounds (`Projectile::Army`, the gun's round's
  `Velocity` alone); the late start by overshoot is not ported.
- **A round is seen as its own model.** Its template's `ModelName` is a
  glowing streak in its faction's colour, 2.1 m long on rifles' and
  machine guns' rounds, 9.3 m on miniguns' and chain cannons', none on
  shotguns', sniper rifles' and the anti-material rifle's (from samples).
  The port draws it on the flying rounds. Her vehicles' and emplaced
  guns' hits are still settled as they fire, with the model flown after.
- **The drop over range is per metre.** A round's damage is
  `max(DamageMinimum, Damage - DamageDropoff x min(d - DamageDropoffStart,
  DamageDropoffStop))` for d metres flown past `DamageDropoffStart`. The
  port reads `DamageDropoff` as a share of `Damage` lost over a range
  (inferred), which is a different curve.
- **The player's headshots do 1000 times the damage.** The port has no
  headshots.
- **Bullets go on into cars.** A rifle round that strikes a car (and a
  large round that strikes a car or an armoured target) is cast 2 m
  further, and what it meets inside takes the hit too.

## The gun's state

A gun has two records:

- The **runtime weapon** (`RuntimeWeaponProjectile`, registered by
  `Type_RuntimeWeaponProjectile` 0x823C12B0, looked up in the store at
  0x836561E0). It holds the time between shots (+0x3C, 60 /
  `RateOfFire`), the aim cones (+0x40, +0x44), the flags (+0x50), the
  shots fired this pull (+0x52), the coupled hardpoints (+0x53, +0x55,
  +0x56), `iBulletsPerShot` (+0x54), the magazine model node (+0x57),
  the recoil push (+0x58) and the ammunition template (+0x30).
  **Traced.**
- The **weapon state** (store 0x83656194). It holds the aim direction
  (+0xC), the holder (+0x18), the spare clips (+0x24), the weapon's kind
  (+0x26, top two bits: 0 a gun, 1 thrown, 2 placed), the cooldown (+0x2C,
  seconds), the rounds in the clip (+0x30) and the state flags (+0x32,
  with 0x08 = empty and waiting to reload). **Traced.**

## The fire cycle

**Each frame** (`Gun_Update`, 0x8227F958): **Traced.**

1. The cooldown loses `dt`. If the trigger is not held, it stops at 0, so
   a gun can't save up shots while idle. While it is held, the cooldown
   may go below 0 and carries into the next shots.
2. The gun's spread settles (0x8227F7A8, already ported) and its aim
   direction is taken from the muzzle to the aim point.
3. If the trigger is held, the clip has a round and the cooldown is at or
   under 0, the gun fires (`Weapon_Fire`, 0x82284678).
4. A semi-automatic gun (`FireType` 1) releases its trigger after the
   shot (`Weapon_StopFire`, 0x822832F8). The player must pull again.
5. An empty clip with spare clips left (or unlimited ammunition) sets the
   empty flag. The reload follows.

**A shot** (`Gun_ShotLoop`, 0x82283A10): **Traced.**

1. On the first shot of a pull (shot count +0x52 at 0), the cooldown is
   set to 0.
2. The overshoot is `max(0, -cooldown)`: how late this shot is. The round
   is started that far along its path (see below).
3. The clip loses one round and the shot count goes up by one.
4. `iBulletsPerShot` rounds are made, each with its own scatter
   (0x822838B0, already ported), through `Projectile_Spawn` (0x82297C00).
5. The cooldown gains the time between shots.
6. An automatic gun (flag 0x400) goes back to step 2 while the gun is
   ready (`Gun_Ready`, 0x8227F908: a round in the clip and the cooldown at
   or under 0). A semi-automatic gun stops after one.
7. After the shots, the gun posts its fired message (0x82287110). It
   pushes its holder by the recoil (+0x58, when over 0.0001), rumbles the
   firing player's pad, and spawns the muzzle flash and the spent case
   (flags 0x40 and 0x80, the case only within 20 m of the camera).

**Before the shot** (`Weapon_Fire`, 0x82284678): **Traced.**

- The shooter's face takes the angry expression for 1 to 2 seconds
  (0x8320B490).
- The AI hears the shot by class (0x822F1A60). The class comes from the
  ammunition's `DamageKey`:
  - `Bullet` is 0;
  - `BulletLarge` is 1;
  - `Rocket` and `RocketLarge` are 2;
  - a thrown weapon is 3;
  - a placed one is 4.

**The reload** (`Gun_ReloadDone`, 0x82285118): **Traced.**

- No template field gives the reload's time. The reload ends when the
  holder's animation sends its event (message 0x68C8D46E, through
  `WeaponUser_OnMessage` 0x82280930 to 0x822853F8). The clip's length is
  the reload's length.
- **Sooner at `weaponshowmag`** (2026-12-10). The same handler takes the
  clip event `weaponshowmag` (0x019FE797) to `Weapon_StartReload`
  0x82285548 with its "instant" argument set, which fills the clip and
  clears the reloading flag (0x80) there and then. A reload clip with that
  event ends the reload at it: the rifle's `ReloadIdle` at 0.51 s of 1.00 s,
  `ReloadRun` at 0.63 s; the pistol's clips have none (1.00 s at
  `reloadweapon`); the rocket class's has both at 1.10 s (`heroactions`
  example). Traced.
- Launchers reload as the rifle does, through the rocket class's reload
  clip (flag 0x1000, hand-held). Ported 2026-12-10; the port's 2.5 s was
  invented. Inferred: with no clip to play, the reload finishes at once.
- The clip is filled to `iClipSize`. A spare clip is used up, unless the
  ammunition is unlimited: the template's +0x1E is -1, or the holder is in
  the unlimited-ammunition store 0x83657F28.
- The `magazineA`.. nodes of the gun model show or hide with the rounds.

## The round

**Spawn** (`Projectile_Spawn`, 0x82297C00): **Traced.**

- Rounds come from a pool of 80 (0x82F12E18) and are reused by template.
- A round that counts against the limits is not made at all while 75
  pooled or 30 other such rounds are alive (0x8313424C, 0x83134250).
  Which rounds count is not settled.

**Launch** (`Projectile_Launch`, 0x82298208): **Traced.**

- **Speed:** `Velocity` from the ammunition's `ControllerVelocity` (store
  0x83652928, +8), times `HumanBoost` (+0x14) when the player fires it,
  from a vehicle's gun too. The test is the gun's +0x1C, its player: the
  same handle finds the camera in the player pool (0x83657FA8) for the
  re-aim below. A soldier's gun has none, so his rounds fly at `Velocity`
  alone (32 to 60 m/s; an RPG's rocket 25). Ported
  (`m2_engine::weapons::launch_speed`), for her vehicles' and
  emplacements' shells and rockets too.
- **Who marks the gun:** 0x82286078(gun, holder) looks the holder up in
  the player pool (0x83657FA8; 0 if none) and 0x82285FE0 writes the
  holder to the gun's +0x18 and that player to its +0x1C, then does the
  same for the guns linked to it (table 0x83656008). A player's seat
  control calls it when she takes or changes a seat's gun (0x8242E380),
  and with no holder when she leaves it (0x8242E268); an AI rider's
  weapon choice calls it with the rider (0x822EE8E8), who is in no pool.
  `MaxVelocity` does not cap it here. `ControllerVelocity` also holds
  `MinVelocity`, `Accel` and `AccelTime`. Their reader is not traced.
- **Late start:** the round is moved speed x overshoot along its
  direction at once, with a sweep test over that stretch.
- **The player's rounds** are re-aimed from the muzzle so that they pass
  through the camera's aim point. The muzzle is not on the camera's line,
  so without this they would miss the crosshair.
- **Water:** a round made under the water's surface dies at once.

**Flight** (`Projectile_Step` 0x82297230, `Projectile_HitTest`
0x82296940): **Traced.**

- Each step tests the line the round flew:
  - first, the water's surface: a round entering water strikes it, with
    the water's damage key 0x5DA4C94E;
  - then a ray against the world.
- The body falls by `GravityScale` (`ProjectilePhysics` +0x18, passed when
  the body is made, 0x822980C8). Drag and range are not in this path.
- **Where a flight ends** (traced 2026-12-10): a round has no range or
  lifetime. The flight loop (0x82298E50) removes it (0x82298CD0) after a
  hit, or once its place leaves the map's box: 0x82296660 sets flag
  0x40000000 at +0x9C when `Map_PointInBoundsAndZones` (0x82295BD0)
  fails for it. Its radius there (+0x88) is 0 from the constructor
  (0x822962F8), so the players' zones never count; the spawn tests its
  start with radius -1. The box is the world cell grid's (0x836321FC to
  0x83632210). The round pool's trim (over 50 rounds, one past 200 ticks)
  is the only other end. The port takes the box as the island's 8000 m
  square (`combat.rs` `round_reach`; its heights are not read).

## A hit

**The damage** (`Projectile_HitTest`): **Traced.**

1. Start from `Damage` (`ProjectilePhysics` +4; 100 if the round has no
   `ProjectilePhysics`).
2. Apply the drop over range. Take d, the distance flown to the hit. If
   `DamageDropoff` (+8) is not 0 and d is past `DamageDropoffStart`
   (+0xC), the damage is
   `max(DamageMinimum, Damage - DamageDropoff x min(d - Start, DamageDropoffStop))`.
   `DamageMinimum` is +0x14 and `DamageDropoffStop` is +0x10, the most
   metres of drop.
   - For example, the carbine round (6, minimum 3, start 15, stop 50,
     dropoff 0.1) does 6 up to 15 m, 4.5 at 30 m, and 3 from 45 m.
   - The port's reading gives 5.7 at 30 m and 5.4 at 50 m.
3. A round the player fired (flag 0x80000) is multiplied by
   `HeroMultiplier` (+0x1C).
4. The struck part's damage key comes from its node, up to the whole
   (0x82398D48, already ported).

**The headshot** (`Hit_IsHeadshot`, 0x8228BB90): **Traced.**

- The player's round counts as a headshot on a person when its line passes
  the head node (0x705C4508): from the hit point to the head, d metres
  away, the line's cosine is at least `d / sqrt(d² + 0.025)`. That is
  roughly within 0.16 m of the node.
- The hit is then given to the head node (0x82398EA0), and `Hit_Apply`
  multiplies the damage by 1000.
- A headshot on someone who is not a player, and is not marked by
  0xDCC8B14D, counts toward `ACHIEVEMENT_SHOOTTHRILL`.

**Applying the hit** (`Hit_Apply`, 0x8228BFA8): **Traced.**

1. The struck body is pushed with strength 40 at the hit point along the
   round's direction (queue 0x8319C8B8).
2. A shape of surface kind 19 lets the round through: no damage. That
   kind 19 is glass is inferred. Traced (2026-12-09): the kind is the low
   5 bits of the struck part's material index (0x8216EE88): the part's
   own entry when its shape has a per-part material list, else the
   shape's default at +0x2C, else 24 with no material data. Which index
   names glass is not settled: the port's `PHY2` shapes carry no
   material (see `m2-engine/src/surface.rs`).
3. If the damage table's cell for this round is over 0, the round is held
   at the hit point, 0.05 m off the surface, for the impact effect.
4. Headshot: x1000 (above).
5. **Into the car:** a `Bullet` round that struck a `Car`, or a
   `BulletLarge` round that struck an `Armor` target, each only with the
   hit's volume (below) none, 0x1BAC1BC7 or 0x3E748631, and a
   `BulletLarge` round that struck a `Car` with any, is cast again from
   2 m before to 2 m after the hit (`Hit_IntoVehicle`, 0x8228BD70). What
   it meets there (a rider) takes the same hit. A rifle `Bullet` never
   goes into an `Armor` target.
   The hit record's word at +0x4C (built by 0x8228D270 from the projectile
   step 0x82296940) is not a model node: it is the id (+0x3C of a contact
   record) of the first volume the round's path passes through, from the
   overlap query 0x821E4A88 inside 0x821E59A8, and 0 when there is none.
   Which volumes carry 0x1BAC1BC7 and 0x3E748631 is not known: no model
   node, `PHY2` part or archive asset is keyed by either hash, and the
   constants appear nowhere else in the program.
   Riders in a `bIsRiderVulnerable` seat (the ZTZ98's and M1A2's
   0xB7B967D0) are struck outside this rule: their bodies stay in the
   world when they sit (0x822A0958 removes the others' through
   0x821819E8), so a round's cast meets them like anyone on foot.
6. The person's hit reaction runs (0x82421728).
7. The damage goes through the damage table: the cell for the struck key's
   row and the round's `DamageKey` column (0x823987D0), applied where the
   damage is over 0.001 (0x82287CF8, already ported for crashes).
   Friendly fire: the round carries its shooter's faction (+0x7C, or -1
   from a vehicle), and the struck object's faction (0x836539A4) is
   compared with it before applying. The exact rule is not settled.

**A struck player's pad** rumbles (0x831BAAE0). The strength is
`min(4, sqrt(damage / most health x cell x 240))` (most health 120 when
unknown). The duration is 0.25 + 0.0625 x the strength. **Traced.**

## Damage types and armour

- **Damage types** are the ammunition's `DamageKey`, for example
  `Bullet`, `BulletLarge`, `BulletAM`, `Rocket`, `RocketLarge`,
  `Explosion`, `ExplosionLarge`, `Airstrike` and `BunkerBuster`. Each one
  is a column of the damage table.
- **Armour** is the struck thing's `ModifierKey`, for example `Human`,
  `HumanArmor`, `HumanBodyArmor`, `HumanHVT`, `Armor`, `MediumArmor`,
  `WeakPointCar` and `Building`. Each one is a row of the damage table.
- There is no separate armour value. The `ArmorNone` to `ArmorHeavy`
  fields (`Schema_AiWeaponHint`, 0x823F4F10) only tell the AI which
  targets a weapon suits.
- The table is ported (0x823987D0).

**Traced** (the field lists from the schemas). **From samples** (the key
names).

## Already mapped elsewhere

- **Health, death and nodes:** 0x822889F8, 0x82289020 and 0x82289650,
  ported in `m2-game` `node_damage.rs`.
- **Blast damage:** `max(least, damage x clamp(1 - d / radius, 0, 1))`
  before the table's cell (0x82291640), ported in `durability.rs`.
- **The blast's push** (0x8215CA38) and **the blast launch** are ported.
  `BLAST_PUSH` on people is still invented.
- **Homing:** locks, cones and missile steering (0x82294318, 0x82293280),
  ported in `homing.rs`.
- **Scatter:** widen and settle (0x822838B0, 0x8227F7A8), ported.

## Port checklist

1. **Fire cycle:** keep a cooldown that gains 60 / `RateOfFire` per shot
   and loses `dt` per frame. Reset it to 0 on a new pull, and stop it at
   0 while the trigger is up. Fire again in the same frame while it is at
   or under 0 and the clip has rounds.
2. **Rounds fly:** give rifle and machine-gun rounds a flying body at
   `Velocity` x `HumanBoost` with no `MaxVelocity` cap, started speed x
   overshoot along, and test each step's segment. Re-aim the player's
   rounds through the camera's aim point.
3. **Drop over range:** replace `Ammo::damage_at` with
   `max(DamageMinimum, Damage - DamageDropoff x min(d - Start, Stop))`,
   then apply `HeroMultiplier` for the player.
4. **Headshots:** the player's rounds whose line passes within roughly
   0.16 m of the head node do x1000, and count toward the achievement.
5. **Into the car:** cast `Bullet` and `BulletLarge` hits on cars (and
   `BulletLarge` hits on `Armor`) 2 m on, and hit the riders.
6. **Hit push:** strength 40 at the hit point. Glass (surface 19) lets
   rounds through.
7. **Reload:** let the reload animation's event fill the clip, and remove
   `RIFLE_RELOAD`'s invented 2 s fallback where a clip exists.
8. **Measurement:** before and after each change, record:
   - shots fired in 10 s by the carbine and the machine gun at 30 and
     60 fps;
   - the damage of a carbine round at 10, 30 and 60 m;
   - the time from shot to hit at 100 m.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82284678 | `Weapon_Fire` | Fires by kind; face; noise class |
| 0x822844B0 | `Weapon_FireAlong` | Forced shot along a given line |
| 0x82283A10 | `Gun_ShotLoop` | Clip, rounds, cooldown carry, effects |
| 0x8227F958 | `Gun_Update` | Per frame: cooldown, aim, fire, empty |
| 0x8227F908 | `Gun_Ready` | Round in clip and cooldown at or under 0 |
| 0x822832F8 | `Weapon_StopFire` | Trigger up: shot count 0 |
| 0x82280530 | `Weapon_Reset` | Holster or drop: fire state cleared |
| 0x82285118 | `Gun_ReloadDone` | Fills the clip; spare clips |
| 0x822836A8 | `Weapon_CanUse` | Gun or throwable ready, holder free |
| 0x82280930 | `WeaponUser_OnMessage` | Reload done, fire and drop messages |
| 0x82280FF8 | `WeaponUser_OnState` | Holder state changes cancel fire and reload |
| 0x8227E758 | `WeaponUser_ReleaseThrow` | Lets a cooked throwable go |
| 0x82297C00 | `Projectile_Spawn` | Pool of 80; limits 75 and 30 |
| 0x82297730 | `Projectile_PoolTake` | A free pooled round |
| 0x82298208 | `Projectile_Launch` | Speed, late start, re-aim, water |
| 0x822980C8 | `Projectile_MakeBody` | The round's body, `GravityScale` |
| 0x82297230 | `Projectile_Step` | One flight step |
| 0x82296940 | `Projectile_HitTest` | Water, ray, headshot, damage, rumble |
| 0x822963B0 | `Projectile_Place` | Moves the round and its effects |
| 0x8228D270 | `HitRecord_Build` | Fills a hit record |
| 0x8228BFA8 | `Hit_Apply` | Push, glass, x1000, into the car, table |
| 0x8228BD70 | `Hit_IntoVehicle` | 2 m cast on into a car |
| 0x8228BB90 | `Hit_IsHeadshot` | Line past the head node |
| 0x8228BF38 | `Object_IsVehicleKind` | Kinds 2, 3, 4, 10 |
| 0x82287AD8, 0x8228CFA0 | `CachedStoreLookup` | Store look-up kept per generation |
| 0x823EFEF0 | `Schema_ProjectilePhysics` | Mass, Damage, the dropoff fields, DamageMinimum, GravityScale, HeroMultiplier |
| 0x823EFB30 | `Schema_ControllerVelocity` | Min/Max/Velocity, Accel, AccelTime, HumanBoost |
| 0x823EFD40 | `Schema_HomingProjectile` | MaxAngle, TurnSpeed, DetonationDistance |
| 0x823F4F10 | `Schema_AiWeaponHint` | Armour hints, fire range, bursts |
| 0x823F4E50 | `Schema_RadiusDamage` | Radius, MinDamage, MaxDamage |
| 0x823A5F70, 0x823A6130, 0x823C12B0, 0x823C17E8, 0x823C2710, 0x823ADE90, 0x823AC698 | `Type_*` | Register `RuntimeProjectile`, `RuntimeFakeProjectile`, `RuntimeWeaponProjectile`, `RuntimeProjectileThrown`, `RuntimeAirstrikeProjectile`, `ProjectilePhysics`, `WeaponProjectileBase` |

## Still open

- Who reads `MinVelocity`, `Accel` and `AccelTime`. (What ends a
  round's flight is settled above: a hit or the map's box.)
- Which rounds count against the 75 and 30 limits.
- The friendly-fire rule in `Hit_Apply`. The faction is compared, but the
  outcome in 0x82287CF8 is not read.
- What `RuntimeFakeProjectile` is for (made by 0x822994C0 for re-aimed
  player rounds).
- The thrown weapons' cook and release path (0x8227F600, 0x8227E560).
- `DetonationDistance` (`HomingProjectile` +8).
