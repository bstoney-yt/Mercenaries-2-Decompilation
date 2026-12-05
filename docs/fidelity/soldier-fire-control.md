# Soldier fire control: aim, lead, reach and bursts

Round 80 (2026-12-03). This page answers how well an AI soldier shoots in
the Xbox 360 program:

- how far off his aim wanders, and what makes it worse;
- whether his own movement or his target's speed changes it;
- how far away he will fire;
- how long his bursts and pauses are.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given to these functions in the project's Ghidra database
(tag `r80`). The gun's own fire cycle, its spread per round and the
round's flight are in [weapons.md](weapons.md); a vehicle gunner's lead
and drop are in the port's `m2-engine` `gunner_aim.rs`.

## Summary

- **One fire control for everyone.** Soldiers on foot, gunners of cars,
  boats and tanks, and fixed turrets all aim and fire through the same
  think, `FireCtl_Think` 0x822C95D8. Its callers are the soldier step
  (0x822B3130), `TakeCover` and `RadioIn` (0x822B3A70, 0x822B4220) and
  the car, boat, tank and turret attack tasks. Traced.
- **The miss is a wandering offset.** The aim point is moved off the
  target by an offset that springs toward a random goal. Its size comes
  from the soldier's `Accuracy` and `Honorable` attributes and from how
  far the target faces away from him. It is scaled by distance: none
  within 2 m, all of it from 40 m. Traced. The port has this
  (`AimWander`).
- **His own movement does not matter.** None of the aim functions reads
  the shooter's speed. Traced.
- **The target's speed matters only through the lead.** A target seen
  within the last 0.1 s is led: the aim point is where it will be when
  the round arrives. The size of the miss does not depend on the target's
  speed. Traced. **Gap:** the port's soldiers aim at her current place.
- **Reach.** A person fires out to 1.1 × his gun's `FireRange` (80 m
  with no `WeaponHint`); a vehicle gunner to 1.0 ×. A person stops
  after 2 s without seeing his target, a vehicle gunner after 5 s.
  Traced (the person/vehicle split is Inferred from the object kind).
  **Gap:** the port uses `FireRange` exactly and has its own timings.
- **Bursts.** Each burst's length and the pause after it run straight
  from the close values at `MinFireRange` to the far ones at `FireRange`.
  The pause is doubled while no player's camera has the shooter in view.
  There is no random jitter. Traced. **Gap:** the port's soldiers and
  gunners switch to the close values within an invented 15 m and add
  ±25% jitter. The port's AI pilots already use the 360's cycle.

## How the aim wanders

`AiAim_WanderedPoint` 0x822BFD90 runs each think of the fire control
(`FireCtl_UpdateAim` 0x822CB030), and its result is the weapon's aim
point (`WeaponState_SetAimPoint`). Traced.

1. **How badly he aims.** Let `a` = 0.7 × (1 − `Accuracy`). The miss
   share is `s` = (1 − a) × k + a, where `k` is
   `AiAim_TargetFacingAway` 0x822BFAC0:
   - `k` is the shooter's `Honorable` × (cos θ + 1) / 2. θ is the angle
     between the target's facing and the shooter's line to it, so a
     target with its back turned gives the full `Honorable`;
   - `k` is 0 when the target is not a character, or is of one object
     kind (its flags' kind bits equal to 4).
   `Accuracy` and `Honorable` are the mind's +0x1720 and +0x1728
   (Inferred: the port reads the same two attributes for this formula). With
   two players (`Ai_FrameUpdate` 0x822F7E28 sets the flag 0x83134267 when
   the player count is over 1), +0x1724 and +0x172C are used instead
   unless they are -1. These are co-op values and are not ported.
2. **The goal.** `AiAim_PickWanderGoal` 0x822BFCA8 picks a point in the
   plane square to the line of fire. Its angle from the side is
   π/2 + 0.3π × n1, and its distance out is (n2 × w + r) /
   (0.8 × sin + 1.6). Here n1 and n2 are normal picks,
   r = (14k + 1) × s and w = 2s(1 − s).
3. **The spring.** `AiAim_SpringWander` 0x822BFFC0 moves the offset
   toward the goal. Its velocity gains (0.3 × gap + 50 × the gap's
   change) × dt and is held to 5 m/s. Within √(0.1w + 0.05) of the goal,
   a new goal is picked.
4. **Distance.** The offset is applied times (d − 2) / 38 of the
   distance d to the target, held to 0..1.
5. **A nearby object.** When `s` is over 0.5, the target is a
   character and the shooter's current weapon record (store 0x836524A0)
   is of kind 0 or 1 with its +0x1C short at 1, he aims instead at the
   nearest object of one table (0x83653778) within 10 m of the target
   (`AiAim_NearbyObjectPoint` 0x822BF8A0). The choice is kept until the
   target moves 8 m. Which weapons and which objects these are is Open.

## The target's motion and the lead

In `FireCtl_Think` 0x822C95D8. Traced.

- Every 0.25 s the fire control keeps the target's place. It holds the
  last four. The target's velocity is the newest place less the oldest,
  times 1.3333 (over the 0.75 s between them).
- When the target was seen within the last 0.1 s, the aim point is its
  place plus that velocity × the round's time there (`Aim_LeadTime`
  0x822D5620). That time is the distance over the round's speed less the
  target's speed toward the shooter, or 1000 s when that is not over 0.
  Seen longer ago, the aim is at the place where it was last seen.
- A round whose ammunition has a `GravityScale` is aimed up by the drop
  on the way (the arc solver 0x828542C0, at the world's gravity × the
  scale).
- The port's vehicle gunners and soldiers on foot both do all of this
  (`gunner_aim::aim`). A soldier's watch is `Npc::lead`, kept in
  `Combat::npc_aim_step` and started afresh when he turns between her and
  another army. "Seen within 0.1 s" is his last look (`Npc::just_saw`;
  the port looks every 0.2 s: inferred). A blocker he shoots at is not
  led.

## Reach, too near and lost

In `FireCtl_Think`. Traced, except where marked.

- **Too far:** the flat distance to the aim point is at least `FireRange`
  × 1.1 for an object of kind byte 0, × 1.0 otherwise. With no
  `WeaponHint`, the range is 80 m (0x820BAF98). Inferred: kind byte 0 is
  a person (the helicopter tasks test for 3).
- **Too near:** the flat distance is at most `MinFireRange`.
- **Lost:** the target unseen for 2 s (a person), 5 s (others), or 30 s
  after a hit gave the aim point. The fire control stops firing.

## Bursts and pauses

`FireCycle_BurstAndPause` 0x822F0098 works out a burst and a pause for a
target d metres off (d is the 3D distance). Traced.

- t = (d − `MinFireRange`) / (`FireRange` − `MinFireRange`), held to
  0..1 (0 and 100 m with no hint).
- The burst is `BurstOnCloseLength` + (`BurstOnLength` −
  `BurstOnCloseLength`) × t, or `BurstOnLength` when the close value is
  -1. A `SingleShotWeapon` has a burst of 0.
- The pause is the same between `BurstOffCloseLength` and
  `BurstOffLength`.
- With no `WeaponHint`, both are 2 s.
- **Out of view:** the pause is doubled unless one of the local players'
  cameras (list at the world record's +0x438, 0x54 bytes each) has the
  shooter within 1.5705 rad of its heading (0x822EC720).

`FireCtl_Think` runs the cycle. Traced, except where marked.

- A burst starts when the shooter is ready and his timer (+0x30) has
  reached minus the pause. The timer is set to the burst.
- A burst of 0 or less fires one forced shot (`FireCtl_SingleShot`
  0x822D4B98, a trigger press and release). A longer one holds the
  trigger (`Weapon_StartFire`) so that the gun fires at its own
  `RateOfFire`.
- When the timer reaches 0, the trigger is let go (`Weapon_StopFire`).
  Inferred: the timer counts down by the frame time elsewhere in the
  think.
- Each burst's start posts the AI message 0x065BD62D and a shout
  (`Mind_Shout`, 0.7, 0x58).
- The helicopter's attack (`HeliAttack_FireCycle` 0x822B0578) runs the
  same cycle, with a fifth of the pause on an attack run. The port has
  this (`FireCycle`).

**Example**, the assault rifle's hint (`MinFireRange` 1, `FireRange` 70,
`BurstOnLength` 0.8, `BurstOffLength` 9, `BurstOnCloseLength` 0.8,
`BurstOffCloseLength` 1.5): at 35.5 m, t = 0.5, so each burst is 0.8 s
and each pause 5.25 s, or 10.5 s out of view. The port today gives the
far pause of 9 s ± 25% from 15 m on.

## The spread of each round

This is already ported and unchanged (see [weapons.md](weapons.md)).
`Gun_SettleSpread` 0x8227F7A8 narrows the cone each frame by
`ScatterPerShot` over the gap between rounds × 0.5 with the trigger held,
or × 2 without. It holds the cone between `ScatterMin` and `ScatterMax`,
or the aim-mode pair when the holder's record (store 0x83657304) has
+0x3E bit 0x8000. Each round widens it by `ScatterPerShot` (0x822838B0).
Traced.

## Port comparison

| What | 360 | Port today |
|---|---|---|
| Wandering miss | `Accuracy`, `Honorable`, target facing, (d − 2)/38 | Same (`AimWander`) |
| Shooter's own movement | Not read | Not read |
| Lead of a moving target | 4 places, 0.25 s apart; lead when seen within 0.1 s | Same (soldiers: seen at the last look) |
| Drop | Aim up by the arc when `GravityScale` is set | Same |
| Reach | 1.1 × `FireRange` for a person; 80 m without a hint | `FireRange`; stand-in 70 m |
| Lost | 2 s for a person, 5 s others | Own timings |
| Burst and pause | Straight between close and far by distance; pause × 2 out of view | Close within 15 m (invented), ±25% jitter (invented); pilots match |
| Nearby-object aim when s > 0.5 | Some weapons | Not ported (Open) |
| Co-op accuracy fields | +0x1724, +0x172C | Not ported (co-op is later) |

## Port checklist

1. Soldiers lead a moving target: keep her place every 0.25 s (the last
   four), lead when seen within 0.1 s, and aim up for drop. Reuse
   `gunner_aim::Watch` and `gunner_aim::aim` in `combat.rs` for
   `npc_shoot`. GAPS row 31.
2. Soldiers and gunners fire in `FireCycle` cycles. Drop
   `FireHint::CLOSE`, `FireHint::burst(close)` and `PAUSE_JITTER` from
   `npc.rs` and `combat.rs` `gunner_burst`. GAPS row 32.
3. A person fires out to 1.1 × `FireRange` (80 m without a hint), stops
   at `MinFireRange`, and gives up after 2 s unseen. GAPS row 33.

## Open

- What the nearby-object aim is for: which weapon records have kind 0
  or 1 with +0x1C = 1, and which objects table 0x83653778 holds.
- Where `FireCtl_Think` counts its burst timer down.
- What the flag at +0x10 of the fire control's +0xD0 word (30 s before
  lost) is set by.

## Function index

| Address | Name | Role |
|---|---|---|
| 0x822C95D8 | `FireCtl_Think` | Target motion, lead, drop, reach, lost, burst cycle |
| 0x822CB030 | `FireCtl_UpdateAim` | Wandered aim point to the weapon |
| 0x822BFD90 | `AiAim_WanderedPoint` | Miss share s; nearby object or wander |
| 0x822BFAC0 | `AiAim_TargetFacingAway` | `Honorable` × facing-away share |
| 0x822BFCA8 | `AiAim_PickWanderGoal` | Random goal in the plane square to the line |
| 0x822BFFC0 | `AiAim_SpringWander` | Spring to the goal; distance scale |
| 0x822BF8A0 | `AiAim_NearbyObjectPoint` | Nearest listed object within 10 m |
| 0x822D5620 | `Aim_LeadTime` | Round's time to the target |
| 0x822F0098 | `FireCycle_BurstAndPause` | Burst and pause by distance; out of view × 2 |
| 0x822B0578 | `HeliAttack_FireCycle` | Helicopter's cycle; a fifth of the pause on a run |
| 0x822D4B98 | `FireCtl_SingleShot` | One forced shot |
| 0x8227F7A8 | `Gun_SettleSpread` | Spread settling per frame |
| 0x822F7E28 | `Ai_FrameUpdate` | AI frame; two-player accuracy flag |
