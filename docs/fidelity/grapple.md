# Grappling hook, movement effects and the people's physics jobs

This page covers 0x82171C00-0x82180000 of the Xbox 360 program, the
code around a person's physics (`HumanPhys`) that
[locomotion.md](locomotion.md) does not already cover:

- the **grappling hook**: its message queue, the line-of-sight test,
  the rope constraint, and letting go;
- **movement effects**: footstep effects from the particle table, the
  swim wake, a splash, and plants bent by people moving;
- the **job plumbing** that runs every person's Havok proxy, and a set of
  small event queues.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `grapple-2026-12-02`). The Havok character proxy itself
(manifold update, `StSlexMove`) is Havok library code and is only named
here.

## Summary

- Traced: a grapple is a message on queue 0x8326DE80. **Kind 0** fires,
  **kind 1** lets go (`Grapple_ReadMessages` 0x82171CE0).
- Traced: before the line starts, the game checks it can see the
  target: a ray from **1.8 m above her feet** to the target's hardpoint
  **0x892CF579** (Inferred: the grapple point), with the solid-world mask
  0x223F6FDA. The ray must hit the target, and a second ray from the hit
  back to the hardpoint must too. The line attaches at that hit point.
- Traced: the line is a **rope constraint**. Its length is the distance
  from her hold point to the hit **plus 5 m**, at most **2,000 m**
  (`Grapple_Attach` 0x82174408). Her hold point is a height from her
  0x83651CAC component (+4) plus **1.12 m**.
- Traced: while hooked she is added to the target's list of attached
  objects; letting go removes her and stops three sounds.
- Traced: a moving person spawns a **footstep effect** looked up in the
  particle table: the ground's `ParticleKey` row, column 0x7A313866
  (`HumanPhys_MoveEffects` 0x8217D0A8). Swimmers get a wake effect
  (template 0xF1C7B02E).
- Traced: a moving person **bends plants** through one of 10 shared slots,
  with a strength of their speed (at most 2) smoothed 0.3 new / 0.7 old
  (`HumanPhys_FoliagePush` 0x82177E00).
- The port's grapple (`m2-alpha` `grapple.rs`) aims within an invented
  12 degrees, fires from an invented chest height of 1.3 m and pulls her
  in a straight line. It has no line-of-sight test, no rope, and no
  footstep, wake or plant effects.

## The grapple queue (recovered code)

`Grapple_ReadMessages` 0x82171CE0 reads every message on queue
0x8326DE80 (`GrappleQueue_Read` 0x82175078; `GrappleQueue_Unsubscribe`
0x821751D8, `GrappleQueue_Compact` 0x82175440, `GrappleQueue_Leave`
0x82171C78). A message names the shooter, the target and a kind.

**Kind 0, fire:**

1. It finds the target's hardpoint 0x892CF579. Without one, nothing
   happens.
2. It casts a ray from the shooter's position raised by 1.8 m to the
   hardpoint (mask 0x223F6FDA, ignoring the shooter). The first body hit
   must belong to the target.
3. It casts again from that hit towards the hardpoint. Again the body hit
   must be the target's.
4. The shooter's controller (component 0x836571D4) must be active, or
   the queue stops here. When its state (+0x170) is 0 it posts
   animation event 0x4BB71A5F to queue 0x8323F3C8 (Inferred: the fire
   clip).
5. It starts the line (`Grapple_Start` 0x821721D8) to the target at the
   second hit point.
6. In a network game it sends message 4 with the target and the point.

**Kind 1, let go:** it releases the shooter's line (`Grapple_Release`
0x82172948) and, in a network game, sends message 5.

## The line (recovered code)

- `Grapple_Start` 0x821721D8 refuses when there is no target or point,
  or a line is already held. It records the target and her transform and
  takes the first free slot of the line table at 0x83133E44 (Inferred:
  the drawn rope). The rest is VMX code that does not decompile.
- `Grapple_Attach` 0x82174408 builds the rope (`Grapple_MakeConstraint`
  0x82174708, strength 0.5) between her and the target's body: its length
  is `min(distance + 5, 2000)` metres, measured from her hold point (her
  0x83651CAC component's +4 plus 1.12 m) to the hit. It adds the
  constraint to the world and her to the target's attached list.
- `Grapple_Snapshot` 0x82174208 copies the two ends and the hand links
  each frame; `Constraint_PivotA` 0x82174C68 and `Constraint_PivotB`
  0x82174D60 give the constraint's world pivots.
- `Grapple_Release` 0x82172948 frees the line slot, removes the
  constraint (`Grapple_RemoveConstraint` 0x821745F0) and the three hand
  links, and stops three sounds of set 0x27DE7135 (handles 0x10302952 and
  0xF448FA5F when their flags are set, and 0x7B8369B8 always) through the
  sound queue ([audio.md](audio.md)).
- `Grapple_UpdateHands` 0x82172D10 and `Grapple_Update` 0x821734D0 move
  the hands along the line; both are VMX code that does not decompile.
  How fast the line reels her in is therefore Open here (the port reads
  `ReelSpeed` 10 from `GrappleParameters`).
- She lets go when she goes ragdoll (`HumanPhys_OnRagdollStop` 0x82178438)
  and when her physics is destroyed (`HumanPhys_Dtor` 0x82177A28).

## Movement effects (recovered code)

`HumanPhys_PostUpdate` 0x82178088 runs after each person's step:

- `HumanPhys_MoveEffects` 0x8217D0A8:
  - When the person's animation is of class 0x74C39348 or 0x7B521E43
    (Inferred: on-foot locomotion) and they move faster than 0.01 m/s
    across the ground, it looks up the particle table
    ([interaction-tables.md](interaction-tables.md), kind 2) with the
    ground's key and column 0x7A313866. If the cell names a template,
    it spawns it at their feet, turned to face their way of travel.
  - In states 4 and 5 (Inferred: swimming) on a surface of kind 3 or 4
    (bits 11-13 of the ground's material), it keeps a wake effect
    (template 0xF1C7B02E) 0.3 m behind them; otherwise it removes it
    (`HumanPhys_DropWake` 0x821798E8).
  - When the flag +0x41A is set it clears it and plays template
    0x18CBDA81 at their feet (Inferred: a splash
    on entering water).
- `HumanPhys_FoliagePush` 0x82177E00, for people whose physics is live:
  while they move, they hold one of **10** shared slots (in the wind
  record, 0x82EC5620 +0x134) that bends plants at their position. The
  slot's strength is `0.3 x min(speed, 2) + 0.7 x last`. A still person
  gives the slot back.

## Jobs and queues (recovered code)

- `HumanJobs_Run` 0x8217AEE8 hands a pass over all people to the worker
  threads (`HumanJobs_Dispatch` 0x8217AC00, `HumanJobs_RunWorker`
  0x8217AB48, `HumanJobs_Next` 0x8217B858). `Humans_FrameUpdate` runs it
  for the step pass, up to five extra passes over the people whose move
  is unfinished (`Humans_CollectUnfinishedJobs` 0x8217B458, up to 512),
  and a final pass (see [locomotion.md](locomotion.md)).
- `HumanJob_Integrate` 0x82175CF8 and `HumanJob_Finish` 0x82175D30 are
  the per-person jobs. `Humans_BatchIntegrate` 0x82176068 integrates a
  batch of proxies in one call. `Proxy_Create` 0x8217DF00 builds a
  proxy; `Proxy_Integrate` 0x8217E9D8 is Havok's move.
- Small event queues pushed from here: rider changes
  (`RiderQueue_Push` 0x82174E58, 100 entries, pushed by every seat
  change), deferred impulses (`ImpulseQueue_Push` 0x8217D758, 1,024;
  the queue debris launches use), object deaths (`DeathQueue_Push`
  0x8217D8A0, 1,024; see [death.md](death.md)) and 0x8322DC38
  (`MsgQueue8322DC38_Push` 0x8217D990, 128).

## The port today

| What | 360 | Rust |
|---|---|---|
| Firing | line of sight from 1.8 m up to hardpoint 0x892CF579 on the target | the same two rays (`grapple::hooks_at`, 2026-12-09), after the invented 12-degree aim cone (`AIM_DEGREES`) |
| Attach point | where the ray hits the target | the hook flies to the hit; she is still reeled to the entrance |
| Line | rope constraint, length distance + 5 m (at most 2,000 m) | a straight pull, no rope |
| Letting go | on kind 1, ragdoll or destruction; three sounds stopped | at 3 m short or on `StopGrappling` |
| Footstep effects | particle table, ground key x 0x7A313866 | none found |
| Swim wake | template 0xF1C7B02E, 0.3 m behind | none found |
| Plants bent by people | 10 slots, strength min(speed, 2) smoothed | none found |

## Port checklist

1. Fire the grapple only with line of sight from 1.8 m up to the
   target's hardpoint 0x892CF579, and attach where that ray hits.
2. Hold her on a rope of length distance + 5 m (at most 2,000 m) instead
   of a straight pull; keep `ReelSpeed` for the reel.
3. Spawn footstep effects from the particle table (ground key, column
   0x7A313866) when a person moves faster than 0.01 m/s.
4. Add the swim wake (0xF1C7B02E, 0.3 m behind) in the swimming states.
5. Let moving people bend plants: 10 slots, strength `0.3 x min(speed,
   2) + 0.7 x last`.

## Measurement

Coverage: 100 functions named (tag `grapple-2026-12-02`); 96 are new:
6,332 to 6,428 of 38,832 functions (16.31% to 16.55%).

For the port: with `--grapple`, fire at a flying helicopter from behind
a wall and from in the open, and log whether the line starts, its length
and where it attaches; walk across dirt and grass and count footstep
effects spawned per second.

## Still open

- How fast the line reels her in, and the hand placement (VMX code at
  0x82172D10 and 0x821734D0).
- What the 0x83651CAC component's +4 holds (Inferred: a height).
- Which text hashes to 0x7A313866. (0x892CF579 is `hp_grapple`, found
  by hashing 2026-12-09.) Which helicopter models carry `hp_grapple` is
  unchecked; the port aims at the door of one without it.
- Which animation classes 0x74C39348 and 0x7B521E43 are.
