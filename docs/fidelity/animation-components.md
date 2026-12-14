# Animation components: FaceFX, look-at, bone movers and state tables

This page covers the uncited functions of 0x82418000-0x82424000 of the
Xbox 360 program, between the animation driver
([animation-graph.md](animation-graph.md)) and the animation system
([animation-system.md](animation-system.md)):

- the **FaceFX component** that puts lip-sync and expressions on a face;
- the **look-at** twist of a person's neck and head;
- **bone movers**, six-channel motions planned to reach a target;
- the animation driver's teardown and message handlers, and the
  **human state table** lookups.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `animcomp-2026-12-02`). FaceFX is a licensed library
(FxSDK); only the game's glue is named here.

## Summary

- Traced: the FaceFX component (`FaceFxComp_Ctor` 0x8241C470) is built
  from the model's `FaceFXActor` resource (kind 0x1CF649BB,
  `ResRegFaceFXActor_Kind` 0x8241D6F0) and maps each FaceFX bone to the
  skeleton by name. Each frame (`FaceFxComp_ApplyToPose` 0x8241C798) it
  blends each driven bone between its rest and FaceFX's pose by the
  track's weight, skipping weights within 1.2e-7 of 0 or 1, and marks
  the bones it set. The port already reads these files
  (`m2-assets` `facefx.rs`, `m2-engine` `lip_sync.rs`, `face_graph.rs`).
- Traced: the look-at (`LookAt_TwistBones` 0x8241E9E8) turns one bone by
  the full yaw to the target and the next by **half** of it, after
  clamping the yaw to a limit; a message (`LookAt_OnMessage` 0x8241EF98)
  sets it up from three bones found by name hash (0x705C4508,
  0xC187105B, 0x4C7733ED). Inferred: neck, head and eyes.
- Traced: a bone mover (`BoneMover_Step` 0x8241BB20) steps six channels
  (`MoveChannel_Step` 0x8241C0D8), each planned
  (`MoveChannel_Plan` 0x8241C1C0) in one of three modes: reach a position
  (`MoveChannel_Position` 0x8241BFF0, x + v·t + ½·a·t²), hold a velocity
  (`MoveChannel_Velocity` 0x8241C060) or stop. When none is still moving
  it posts 0xB7DDE7E8 to queue 0x83232DB0. Inferred: scripted bone
  motions such as doors and turrets.
- The port has FaceFX; a look-at of this form and the bone movers were
  not found.

## FaceFX (recovered code)

- `FaceFxComp_Ctor` 0x8241C470 finds the `FaceFXActor` resource through
  the object's model record (store 0x83652B9C), builds an FxSDK actor
  instance, and maps each FaceFX bone to a skeleton bone by name
  (store 0x83658140).
- `FaceFxComp_Update` 0x8241C6F0 advances the actor by dt unless the
  component is idle (state 4).
- `FaceFxComp_ApplyToPose` 0x8241C798 reads the current animation's
  tracks, blends each bone's local transform by its weight (0.55 is the
  default blend of one term, Open which), and flags the bone as set so
  the pose code ([animation-system.md](animation-system.md), bone masks)
  keeps it.
- `ResFaceFXActor_DeletingDtor` 0x8241D700 and
  `ResFaceFXAnimSet_DeletingDtor` 0x8241D8A0 free the two resource kinds
  (`ResRegFaceFXAnimationSet_Kind` 0x8241D890).

## Look-at (recovered code)

`LookAtComp_UpdateAll` 0x8241E090 walks every look-at component (store
0x8365694C); `LookAtComp_ClearFor` 0x8241E228 clears an object's.
`LookAt_TargetXform` 0x8241E7C8 finds where to look: a bone of the
target, its physics body, or a point. `LookAt_TwistBones` 0x8241E9E8
measures the yaw from the first bone to the target, clamps it, and
rotates the first bone by it and the second by half of it. Weapon kinds
0x5E2CD838 with six listed actions skip the twist (Open which actions).

## Bone movers (recovered code)

A mover has six channels of 0x9C bytes. Each channel plans its move when
started: in mode 0 it reaches a target position with a given
acceleration; in mode 1 it holds a velocity; in mode 2 it stops.
`BoneMover_ApplyToPose` 0x8241BBC8 writes the channels into a bone's
transform (three rotations and a position) and flags the bone and its
children. `BoneMover_Step` posts 0xB7DDE7E8 to queue 0x83232DB0 when all
six are done.

## Driver and state tables (recovered code)

- `AnimDriver_Dtor` 0x8241F268 releases its six clip handles
  (`AnimHandle_Release` 0x8241F170) and its pool entries
  (`AnimDriver_ReleaseClips` 0x82421BE0, `AnimPool_Release` 0x82422760).
- `AnimDriver_OnEvent` 0x824200B0, `AnimDriver_OnStateMsg` 0x82421AD8 and
  `AnimDriver_OnActionMsg` 0x82421FB0 handle three message kinds.
- `StateTable_OnMsg` 0x824236A8 looks a value up in the human state table
  (`ResRegHumanStateTable_Kind` 0x82423DD0) by row and column hash
  (`StateTable_FindRow` 0x82423DE0, `StateTable_FindCol` 0x82423F10) and
  posts it on queue 0x83226AE8 (`MsgQueue83226AE8_Push` 0x824238D0, at
  most 1,024).
- `AnimComp_StepTracks` 0x8241AF70 steps an object's animation tracks
  and queues it (at most 64 a frame) for release when none remain;
  `AnimComp_ReleaseIdle` 0x8241B368 releases them.

## The port today

| What | 360 | Rust |
|---|---|---|
| FaceFX | actor per model, bones blended by weight | read and played (`facefx.rs`, `lip_sync.rs`) |
| Look-at | full yaw on one bone, half on the next | not found |
| Bone movers | six channels, position, velocity or stop | not found |

## Port checklist

1. Add the look-at twist: clamp the yaw to the target, give the first
   bone all of it and the next half.
2. Add bone movers for scripted bone motion, with the three channel
   modes and the done message.

## Measurement

Coverage: 64 functions named (tag `animcomp-2026-12-02`), all new: 6,727
to 6,791 of 38,832 functions (17.32% to 17.49%).

## Still open

- The look-at's yaw limit (read at 0x82DE8838) and which bones the three
  hashes are.
- Which objects use bone movers.
- The six actions that skip the look-at.
