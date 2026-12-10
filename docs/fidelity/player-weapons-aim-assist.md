# Player weapons: rounds, range, headshots, aim assist and lock-on

Round 84 (2026-12-03). This page answers four questions about the player's
on-foot guns in the Xbox 360 program:

- does a shot strike at once (hitscan) or fly;
- how damage falls off with range;
- what a headshot is worth;
- how the aim assist and the lock-on work.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names in the project's Ghidra database. The first three questions were
traced in round 12 and are in [weapons.md](weapons.md); this page sums
them up and adds the aim assist, which had not been read.

## Summary

- **No hitscan.** Every round the player fires is a flying object, tested
  for hits along each step it flies. Traced ([weapons.md](weapons.md)).
  **Gap:** the port strikes rifle and machine-gun rounds along a line at
  once (`m2-alpha` `combat.rs` `cast_shot`).
- **Falloff is per metre.** Damage is `max(DamageMinimum, Damage −
  DamageDropoff × min(d − DamageDropoffStart, DamageDropoffStop))` for d
  metres flown past the start, then `HeroMultiplier` for the player.
  Traced. **Gap:** the port's `Ammo::damage_at` reads `DamageDropoff` as
  a share of `Damage` (inferred, a different curve).
- **Headshots do ×1000.** A player's round whose line passes within about
  0.16 m of a person's head node kills outright. Traced. **Gap:** the port
  has no headshots.
- **Aim assist turns the camera, not the round.** The 360 never bends a
  round. Its aim assist is a sticky pull on the on-foot camera's yaw
  toward the target, fading in over 0.25 s and out over 0.5 s, strongest
  at 5 m or nearer and at its "far" strength from 25 m. The gun's record
  only picks one of three built-in strength sets. Traced. **Gap:** the
  port's `AimAssist` angle window and `assisted_aim` (rounds drawn onto a
  soldier's chest, 10 m to 100 m) were invented; now ported as the 360's
  camera pull (`m2-engine` `aim_assist.rs`, `m2-alpha` `pad.rs`,
  `combat::assist_target`).
- **Lock-on is the homing lock.** The player's launchers lock vehicles
  through the homing weapon code; it is already traced and ported
  (`m2-alpha` `homing.rs`). The player has no lock-on for people. Traced.

## Rounds, range and headshots

Traced; full details in [weapons.md](weapons.md).

- A round leaves at `Velocity` × `HumanBoost` when a person fires it,
  starts as far along as the time the shot overshot, and is tested for
  hits each step along the segment it flew (`Projectile_HitTest`
  0x82296940).
- The drop over range is the formula above; d is the distance flown.
- `Hit_IsHeadshot` 0x8228BB90: the player's round counts as a headshot
  on a person when its line passes within about 0.16 m of the head node
  (name hash 0x705C4508). The damage is then multiplied by 1000.

## Aim assist

Traced, unless marked.

**The gun's record.** Each gun's `HumanCameraModifier` record (0x38
bytes; `Schema_HumanCamera` 0x823F0EE0) has these fields:

| Offset | Field |
|---|---|
| +0x00 | `HorizontalAimAssistClose` |
| +0x04 | `HorizontalAimAssistFar` |
| +0x08 | `VerticalAimAssistClose` |
| +0x0C | `VerticalAimAssistFar` |
| +0x10 | `YawSpeed` |
| +0x14 | `PitchSpeed` |
| +0x18 | `CrouchYaw` |
| +0x1C | `CrouchPitch` |
| +0x20 | `RotationSpeed` (a category, or 3 for "pick") |
| +0x24 | `AimAssist` (a category, or 3 for "pick") |
| +0x28 | `Fov` |
| +0x2C | `CrouchFov` |
| +0x30 | `CameraShakeScale` |
| +0x34 | `AimDisruptScale` |

**Picking the set** (`CameraOnFoot_PickFeel` 0x824C3E98, the record's
only reader). It reads the held gun's record, or the camera's own when
the gun has none:

- `AimAssist` 3 picks the aim-assist set from the horizontal values:
  set 1 when the close value is 1.0 or more and the far value is under
  0.1; set 2 when both are under 0.1; set 0 otherwise. Another value is
  the set itself.
- `RotationSpeed` 3 picks the rotation set from `YawSpeed`: set 1 above
  1.25, set 0 from 0.75 to 1.25, set 2 under 0.75.
- From samples: all 24 guns with the field have `AimAssist` 3. The
  machine pistols (close 2, far 0) get set 1; the rifles (close 0.5, far
  1.5) get set 0.

So the vertical values, and the horizontal values beyond these tests,
change nothing.

**The three sets** (`CameraOnFoot_Defaults` 0x824C6150). Each set has
twelve values; the six that drive the assist are:

| Set | Close | Far | Stick moving | Stick still | Full stick | Flagged |
|---|---|---|---|---|---|---|
| 0 | 1 | 1 | 0.7 | 0.7 | 0.2 | 0.8 |
| 1 | 1 | 0.25 | 0.7 | 0.7 | 0.2 | 0.8 |
| 2 | 1 | 1 | 0 | 0 | 0 | 0.8 |

The next two values of the rotation set (1 and 0.5 in each) go to the
look turning (0x824C3CC8). The last four come from the record: `Fov`,
`CrouchFov`, `CameraShakeScale` and `AimDisruptScale` (the last two at a
quarter while aiming).

**Blending.** The on-foot camera update (`CameraOnFoot_Update`
0x824C5520) springs its working values toward the picked set at rate
0.5 a frame (`CameraOnFoot_BlendFeel` 0x824C4038), so a gun swap eases
in.

**The stick strength** (`CameraOnFoot_AimAssistStrength` 0x824C5098,
called from the look turning `CameraOnFoot_LookInput` 0x824C5200):

- With a target, the strength is the set's "stick still" value when the
  look stick is under 0.05, "full stick" above 0.98, and "stick moving"
  between. A flagged case takes "flagged" (Open: what sets the flag).
- In the first 3 s of aiming down the sights, it is 0.7 with the stick
  moving and 1.0 with it still instead.
- The strength is sprung toward that value, at rate 0.9 when falling.

**The pull** (`AimAssist_StickyYaw` 0x824BAB40):

- It keeps the target's yaw offset from the camera when it locks on.
- Time on target counts up to 0.25 s; the fade-in is that time × 4.
- Time since the target was lost counts up to 0.5 s; the fade-out is
  1 − that time × 2.
- When the yaw error grows past the kept offset, the camera's yaw input
  gets a correction of the error times:
  - the range strength, lerp(close, far, clamp((d − 5) × 0.05, 0, 1)):
    the close value at 5 m or nearer, the far value from 25 m;
  - the stick strength;
  - the fade-in and the fade-out.
- It turns yaw only. No pitch pull was seen.

So with set 0 and the stick still, a target drifting sideways is
followed at 0.7 of the drift once it has been on target 0.25 s; pushing the
stick hard cuts that to 0.2.

**Open:** which object the assist targets (the source of the target the
pull reads) and the flagged case.

## Lock-on

Traced and ported; see `m2-alpha` `homing.rs` and
[round-pool-and-seekers.md](round-pool-and-seekers.md).

- A homing launcher's lock (0x82294318) picks the best vehicle in its
  cone (0x822938C0) by angle, range and signature, and needs line of
  sight. The lock takes `LockOnTime`; losing the target resets it.
- Each missile is locked afresh; the missile steers once 0.1 s old
  (0x82293280).
- An AI holder widens the cone to at least 60 degrees; the player keeps
  the weapon's cone.
- No lock-on for people was found: the on-foot aim assist above is the
  only help aiming at a person.

## Port comparison

| What | 360 | Port today |
|---|---|---|
| Rounds | Fly, tested per step | Hitscan `cast_shot` |
| Falloff | Per metre past the start, floor `DamageMinimum` | Share of `Damage` (inferred) |
| Headshot | ×1000 within ~0.16 m of the head node | None |
| Aim assist | Camera yaw pull, three sets, 5 m to 25 m | Ported (target screen test taken as least angle, inferred) |
| Lock-on | Homing lock | Ported |

## Port checklist

1. Rounds fly (GAPS row 43): rifle and machine-gun rounds as flying
   bodies at `Velocity` × `HumanBoost`, each step's segment tested.
2. Falloff (GAPS row 44): replace `Ammo::damage_at` with the per-metre
   formula, then `HeroMultiplier`.
3. Headshots (GAPS row 45): ×1000 within about 0.16 m of the head node.
4. Aim assist (GAPS row 46): drop `assisted_aim` and the angle window.
   Pick the set from the gun's record as above, and add the sticky yaw
   pull to the on-foot camera's yaw input.

   Check: with a rifle and the stick still, a soldier crossing at 10 m
   is followed at 0.7 of his drift after 0.25 s on target; with the
   stick full over, at 0.2; a machine pistol at 25 m follows at 0.25 ×
   0.7.

## Open

- Which object the aim assist pulls toward, and how it is chosen.
- The flagged case of the stick strength (0.8).

## Function index

| Address | Name | Role |
|---|---|---|
| 0x823F0EE0 | `Schema_HumanCamera` | The `HumanCameraModifier` record |
| 0x824C3E98 | `CameraOnFoot_PickFeel` | Picks the aim-assist and rotation sets |
| 0x824C6150 | `CameraOnFoot_Defaults` | The three sets |
| 0x824C5520 | `CameraOnFoot_Update` | On-foot camera update |
| 0x824C4038 | `CameraOnFoot_BlendFeel` | Springs toward the picked set |
| 0x824C5200 | `CameraOnFoot_LookInput` | Look-stick turning |
| 0x824C5098 | `CameraOnFoot_AimAssistStrength` | Strength by stick |
| 0x824C3CC8 | (look turning) | Uses the rotation values |
| 0x824BAB40 | `AimAssist_StickyYaw` | The yaw pull |
| 0x8228BB90 | `Hit_IsHeadshot` | Headshot test |
| 0x82296940 | `Projectile_HitTest` | A round's hit test |
| 0x82294318 | (see `homing.rs`) | Homing lock |
| 0x822938C0 | (see `homing.rs`) | Homing cone |
| 0x82293280 | (see `homing.rs`) | Missile steering |
