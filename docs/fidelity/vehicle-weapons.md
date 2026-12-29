# Vehicle weapons: turret turning, reloads and the shell's flight

Round 78 (2026-12-03). This page answers three questions about mounted
guns in the Xbox 360 program:

- how fast a turret turns and tilts;
- how long a vehicle gun takes to reload;
- the path a tank shell flies.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given to these functions in the project's Ghidra database
(tag `r78-2026-12-03`). Turret set-up, couplings and the sweep test are in
[turrets-and-lights.md](turrets-and-lights.md) and
[usables.md](usables.md); the gun's fire cycle and a round's hit test are
in [weapons.md](weapons.md).

## Summary

- **Yaw is rate-capped.** Each frame a turret turns towards its aim by
  at most `MaxYawSpeed` × dt, with no acceleration or easing. Traced.
- **Pitch is a spring, not a cap.** The barrel's tilt follows its aim
  through a critically damped spring with a stiffness of 8, and
  `MaxPitchSpeed` is not read. Traced.
- **Defaults.** A `Turret` record with no `MaxYawSpeed` or
  `MaxPitchSpeed` turns at 20° a second; the accelerations default to
  1200° a second². Its limits default to ±90°. Traced.
- **Vehicle guns reload at once, if they have ammunition to load.** The
  clip refills on the next trigger pull after it runs dry, with no wait
  but the time between shots, 60 / `RateOfFire`. A gun with no reserve
  stays empty unless its user never runs out. Traced.
- **Shells keep their speed and bend.** A round with a non-zero
  `GravityScale` bends under the world's gravity × `GravityScale` but
  keeps its launch speed. A round with 0 flies straight, and 0 is the
  default. Traced.

## Turret turning

### The record

The `Turret` record (table 0x83652054, read by `Comp_ReadSlow_Turret`
0x823EC738) holds these fields, each with its default:

| Offset | Field | Default |
|---|---|---|
| +0x00 | `Name` | |
| +0x04 | `BoneYaw` | |
| +0x08, +0x0C | `YawRotationAxis`, `YawForwardAxis` | Y, Z |
| +0x10, +0x14 | `MinYaw`, `MaxYaw` | -90°, 90° |
| +0x18 | `MaxYawSpeed` | 20°/s |
| +0x1C | `MaxYawAccel` | 1200°/s² |
| +0x20 | `BonePitch` | |
| +0x24, +0x28 | `PitchRotationAxis`, `PitchForwardAxis` | X, Z |
| +0x2C, +0x30 | `MinPitch`, `MaxPitch` | -90°, 90° |
| +0x34 | `MaxPitchSpeed` | 20°/s |
| +0x38 | `MaxPitchAccel` | 1200°/s² |
| +0x3C, +0x40 | `YawThreshold`, `PitchThreshold` | 0 |

`Turret_Create` 0x82273428 converts the ten angle fields to radians in
the controller (+0x20 to +0x44). A range of under 360° marks yaw or pitch
as limited. The `ControllerTurret` record (0x823F1368) only names the
turret a seat aims (`TurretName`) and its `ControlType`. Traced.

### Each frame

`RtComponents_FrameStep` calls `Turret_UpdateAim` 0x82275B40 for every
turret controller. That calls `Turret_Step` 0x82275608, which does the
following. Traced.

1. The controller has two modes:
   - **Driven**, when the turret is locked (flag 0x80, set by
     `Turret_SetLocked` 0x82273B70 from the seat controls 0x8242E7A0 and
     `Player_RideAim`) or returning to centre (flag 0x20). The angles
     are computed in code and the bones posed from them.
   - **Free**, when neither flag is set. Free yaw and pitch are hinge
     constraints on the owner's body (`Turret_MakeHinge` 0x82273F90),
     moved by a motor action (`Turret_MakeAction` 0x82273C88,
     `TurretAction_SetTarget` 0x821A64B8).
   - A turret with no yaw bone is always driven.
2. **Yaw, driven** (`Turret_StepYaw` 0x82274530):
   - The aim point (+0x0 to +0x8) is taken into the yaw bone's parent
     space and turned into a heading. It is 0 while returning to centre.
   - The error is wrapped to within π of the current yaw
     (`Angle_NearestWrap`).
   - The yaw speed is error / dt, clamped to ±`MaxYawSpeed`.
   - The yaw (+0xC) moves by speed × dt, and the speed is kept at +0x14.
   - If the yaw is limited and passes `MinYaw` or `MaxYaw`, it is held
     at the limit, the speed is zeroed and flag 0x10 is set.
   - There is no acceleration: `MaxYawAccel` is used only by the free
     hinge's motor.
3. **Pitch, driven** (`Turret_StepPitch` 0x822749E8):
   - The aim point is taken into the pitch bone's parent space and
     turned into an elevation.
   - **Close aim (player only).** When the turret is a player's (it has
     a camera record), the wanted pitch is blended with the current one
     by w = min(0.2 × d, 1). Here d is how far the aim point lies in
     front of the muzzle (the pitch bone plus `Turret_BarrelLength`
     along the barrel), and it is never below 0. Within 5 m of the
     muzzle the barrel therefore barely dips towards the aim.
   - **The spring.** The pitch then moves by the critically damped
     smoothing step with stiffness ω = 8:
     - x = 8·dt;
     - e = 1 / (1 + x + 0.48·x² + 0.235·x³);
     - c = pitch − want;
     - t = (rate + 8·c)·dt;
     - rate = (rate − 8·t)·e;
     - pitch = want + (c + t)·e.

     The pitch is at +0x10 and its rate at +0x18. `MaxPitchSpeed` is not
     read here.
   - The limits work as for yaw.
4. When the angles change by more than 1e-4, `Turret_UpdateAim` writes
   0.5 to the owner's component 0x83657D44 +0x64. Inferred: the turning
   sound's timer (see [turrets-and-lights.md](turrets-and-lights.md)).
5. +0x1C is reset to 20 each frame. Open: what it means. The AI copies
   it as its aim error (0x822EE178).
6. Coupled turrets follow (`Turret_CopyToCoupled`).
7. Flag 0x20 (return to centre) clears once both rates are 0.

### The free hinge (outline)

`Turret_MakeHinge` builds a Havok hinge between the turret part and its
parent, with limits from `MinYaw`/`MaxYaw` in degrees. A range within
0.01 of 360° gets limits of ±1e14, so it turns freely. With a motor
asked for, the motor's strength is 3 × the part's mass × the
acceleration field, plus 2 × the parent's term. `TurretAction_SetTarget`
re-aims the motor when its angle error is over 0.001 rad². This mode
covers turrets nobody aims. Traced in outline; the motor's solver is
the physics library's.

### Worked example

Take a turret with `MaxYawSpeed` 30°/s asked to turn 90°. It takes
exactly 3.0 s at a constant rate.

Its barrel asked to rise 10° from rest:
- reaches 59% of the way after 0.25 s;
- reaches 91% after 0.5 s;
- ends within 0.1° after about 1.0 s;
- never overshoots.

## Reloads

`Weapon_StartReload` 0x82285548 starts a reload; its second argument
asks for an instant one. Traced.

1. It needs a holder. Unless the gun's runtime flag 0x200 is set, it
   marks the clip empty (state +0x32 bit 0x08).
2. If the clip is already full (rounds +0x30 ≥ the weapon's clip size,
   +0x1C of store 0x836524A0) or there is no ammunition to load
   (0x8227F600), it returns at once.
3. **The holder's animation.** A gun whose runtime flag 0x1000 is set
   reloads through its holder's animation. Inferred: hand-held guns.
   This happens when the reload is not instant and the holder stands
   free or has its +0x1C set (a person on foot). Then:
   - the holder's user record (store 0x83656BEC) must not be busy;
   - it posts animation request 0x86F6E3D4 or 0x93CD36F9 (picked by
     0x82282CC8) on queue 0x8323F3C8;
   - the reload ends when the animation's event comes back (see
     [weapons.md](weapons.md)).
4. **At once.** Otherwise the reload finishes on the spot. That covers
   any gun without flag 0x1000 (vehicle guns) and a seated holder.
5. It sets the reloading flag (0x80), posts 0xE8B72721 ("reload
   started") on queue 0x83269628, and for an instant reload calls
   `Weapon_FinishReload` 0x822853F8.

`Weapon_FinishReload` calls `Gun_ReloadDone` (fill the clip, use a spare
clip). It also reloads a coupled weapon (runtime flag 0x4, +0x64) and
posts 0x25092A0B. Traced.

**Vehicle seats** (0x8242E7A0): while fire is held, a usable gun fires
(`Weapon_StartFire` 0x82283070). A gun that cannot fire and may reload
(`Weapon_CanReload`) starts an instant-by-default reload. So a vehicle
gun's clip refills on the first pull after it empties, if there is
ammunition to load. Its only pause is the time between shots,
60 / `RateOfFire`, which `Weapon_CanReload` waits for (cooldown ≤ 0).
Traced.

**Ammunition to load** (0x8227F600, asked by `Weapon_CanReload` and
`Weapon_StartReload`): the gun has spare clips (state +0x24), or its
`MaxAmmoReserve` is -1, or its user is in the set 0x83657F28. An object
with an `Ai` component joins that set when it wakes (0x82400128), unless
its flag 0x80 in store 0x8365808C is set; `Object.SetInfiniteAmmo`
(0x823305F0) adds one too. Traced. So a gun with no reserve, as the
AMX-30's `Mounted Heavy MG (Tank) (VZ)` (300 rounds), stays empty once
the player has fired it dry. Inferred: that the player is not in the set
by default.

## The shell's flight

All rounds live in the `RuntimeProjectile` store 0x8365632C.
`Projectile_MakeBody` 0x822980C8 copies `GravityScale` (`ProjectilePhysics`
+0x18, default **0**, `Schema_ProjectilePhysics` 0x823EFEF0) into the
body record at +0x80 (`ProjectileBody_Init` 0x822961A8). The speed goes
in at +0x84 when the round is launched.

Each frame `Projectiles_Step` 0x82298E50 goes through the rounds. Traced.

1. **Last frame's ray.** It reads the ray queued in the last frame
   (`Projectile_Step`, the hit test; rays are answered a frame late, see
   [physics-glue-queries-and-event-queues.md](physics-glue-queries-and-event-queues.md)).
2. **Moving.** It adds dt to the round's clock (+0x68) and moves it by
   that time (`Projectile_Advance` 0x822973D0). It then queues the next
   ray from the old position to the new one, with filter 0x223F6FDA
   (0x222F6FDA in one game mode).
3. **Half rate.** Rounds that count against the round limits (flag
   0x40000 without 0x100000) move only every other frame, alternating
   by a parity bit. They then take two frames' time at once. Traced.
   Inferred: a cost saving for bullets.
4. **Retiring.** A finished round is retired (`Projectile_Retire`
   0x82298CD0): back to the pool, hibernated, or removed.

**The step** (`Projectile_Integrate` 0x82295DF0) splits the time into
sub-steps of at most **0.08 s**. In each sub-step of length h:

- **`GravityScale` 0.** The round moves speed × h along its heading.
- **Otherwise.**
  - Its velocity is taken as heading × speed + g × `GravityScale` × h,
    where g is the physics world's gravity vector.
  - It moves by that velocity × h.
  - It is then turned to face the new velocity.
  - **The speed is not changed.** The next sub-step starts again from
    the same speed along the new heading. Gravity turns the shell
    downward at about g × `GravityScale` / speed radians a second; it
    does not speed it up as it falls.
- The distance flown adds up speed × h (+0x64, which the damage drop
  over range uses).
- A round that leaves the map's bounds is flagged for removal
  (0x40000000).
- A drift record (flag 0x4000000) can push the round sideways with the
  wind. Open: which rounds carry one.

**Worked example.** Take a 72 m/s shell fired level with `GravityScale`
1 and the world's 9.0 m/s², stepped at 60 Hz:

| Range | Drop | Time | Nose down | Drop if ballistic |
|---|---|---|---|---|
| 100 m | 8.9 m | 1.40 s | 10° | 8.7 m |
| 200 m | 36.0 m | 2.85 s | 20° | 34.7 m |
| 300 m | 82.8 m | 4.38 s | 30° | 78.1 m |

The arc is close to a thrown one's at short range, but the nose turns
down at a steady rate and the shell does not gain speed.

## The port today

| What | 360 | Port |
|---|---|---|
| Yaw | capped at `MaxYawSpeed`, no easing | capped (`vehicle.rs` `Aimer`; `game.rs`) — matches |
| Pitch | critically damped spring, ω = 8; `MaxPitchSpeed` unused | the same spring (`vehicle.rs` `pitch_spring`, rate kept per turret) — matches |
| Missing speed fields | 20°/s | 20°/s, limits ±90° (`seats.rs` `turret_angle`) — matches |
| Close aim | pitch blend within 5 m of the muzzle (player) | none |
| Free turrets | hinge on the body, return to centre when released | the turret her seat aimed turns back to centre and rests (`game.rs` `release_turrets`); no hinge |
| Vehicle reload | instant on the next pull, if there is ammunition to load; only 60 / `RateOfFire` | every weapon she fires from a mount runs dry and stays so until the vehicle takes ammunition (`scene.rs` `take_round`; [note](gaps/vehicle-launcher-ammo.md)) |
| Rockets from mounts | re-aimed at the muzzle through the camera's aim point (0x82298208), seen as their own template | the same, on a turret only once laid within 0.06 rad (invented); a helicopter's left as tank shells until #1747 ([note](gaps/helicopter-rockets.md)) |
| Shell path | bends under g × `GravityScale` at constant speed, 0.08 s sub-steps | straight line (`combat.rs` `Projectile::Rocket` ignores `gravity_scale`) |
| `GravityScale` default | 0 | 1.0 in `tuning.rs`, 0.0 in `weapons.rs` |
| Gravity | the world's (9.0) | 9.81 where used |

## Port checklist

1. **Pitch spring.** Replace the pitch rate cap with the critically
   damped step above (ω = 8). Keep the yaw cap. Test: from rest, a 10°
   rise gives 59% (±1%) after 0.25 s and never overshoots.
2. **Speed defaults.** Read a missing `MaxYawSpeed`/`MaxPitchSpeed` as
   20°/s, not 0. Test: a `Turret` record with neither field turns 90° in
   4.5 s.
3. **Close aim.** For her turret, blend the wanted pitch by
   min(0.2 × d, 1), with d the aim point's distance ahead of the
   muzzle. Test: an aim point 2.5 m ahead moves the wanted pitch half
   way.
4. **Return to centre.** On leaving a turret seat, turn it back to yaw 0
   and pitch 0 at the same rules, then let it rest.
5. **Shell arc.** Give `Projectile::Rocket` the 360's step: sub-steps of
   at most 0.08 s; velocity = heading × speed + g × `GravityScale` × h;
   move, re-aim, and keep the speed. Use the world's 9.0 and the ammo's
   `GravityScale` (default 0). Test: 72 m/s level with scale 1 at 60 Hz
   drops 36.0 m (±0.3) by 200 m in 2.85 s.
6. **`GravityScale` default.** Make `tuning.rs` default to 0, as the
   schema does.
7. **Reload.** Keep the cooldown as the only wait, and refill only a gun
   that has ammunition to load.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x823EC738 | `Comp_ReadSlow_Turret` | `Turret` fields and defaults |
| 0x823F1368 | `Comp_ReadSlow_ControllerTurret` | `TurretName`, `ControlType` |
| 0x82273428 | `Turret_Create` | Degrees to radians, limit flags |
| 0x82275B40 | `Turret_UpdateAim` | Per frame; the turning-sound timer |
| 0x82275608 | `Turret_Step` | Driven or free, coupling, return to centre |
| 0x82274530 | `Turret_StepYaw` | Yaw capped at `MaxYawSpeed` |
| 0x822749E8 | `Turret_StepPitch` | Pitch spring, close-aim blend |
| 0x82273F90 | `Turret_MakeHinge` | Free-mode hinge and motor |
| 0x82273C88 | `Turret_MakeAction` | Motor action for a free hinge |
| 0x821A64B8 | `TurretAction_SetTarget` | Re-aim the hinge motor |
| 0x82273B70 | `Turret_SetLocked` | Locked flag (seat controls, ride aim) |
| 0x8242E7A0 | (seat controls) | Fire or reload on the trigger |
| 0x82283070 | `Weapon_StartFire` | Start firing |
| 0x82284FA0 | `Weapon_CanReload` | Reload allowed |
| 0x82285548 | `Weapon_StartReload` | Animated or instant reload |
| 0x822853F8 | `Weapon_FinishReload` | Fill the clip, coupled weapon |
| 0x822980C8 | `Projectile_MakeBody` | `GravityScale` into the body |
| 0x822961A8 | `ProjectileBody_Init` | The body record's defaults |
| 0x823EFEF0 | `Schema_ProjectilePhysics` | `GravityScale` default 0 |
| 0x82298E50 | `Projectiles_Step` | Every round, every frame |
| 0x82297230 | `Projectile_Step` | Last frame's hit test |
| 0x822973D0 | `Projectile_Advance` | Move and queue the next ray |
| 0x82295DF0 | `Projectile_Integrate` | Sub-steps, gravity, constant speed |
| 0x82298CD0 | `Projectile_Retire` | Pool, hibernate or remove |

## Still open

- What turret +0x1C (reset to 20 each frame) means.
- Which rounds carry the wind drift record.
- The tank shells' own `GravityScale` and `Velocity` values in the data
  (the port reads them; not listed here).
