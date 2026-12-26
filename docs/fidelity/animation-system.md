# Animation system, poses, sway joints and the driving pad

This page covers 0x82424000-0x82430000 of the Xbox 360 program, the parts
that earlier pages ([animation-graph.md](animation-graph.md),
[animation-events.md](animation-events.md), [kit.md](kit.md)) leave out:

- the **animation system** (`PgSysAnimation`): which animated objects
  are updated each frame, in what order, and its time budget;
- **poses and skeletons**: the bone table, bind pose and bone masks the
  ragdoll uses to hand bones between animation and physics;
- **sway joints**: a spring on each joint of a swaying part, driven by
  the object's acceleration;
- the **driving pad mapping**: how the player's buttons and sticks
  become a vehicle's inputs.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `animsys-2026-12-02`).

## Summary

- Traced: each frame the animation system collects up to **1,024**
  animated objects with their squared distance to the camera, sorts them
  nearest first (`AnimSys_Collect` 0x8242AFF8, `AnimSys_AddCandidate`
  0x8242B7D0, `AnimSys_SortByDistance` 0x8242DD50), and marks only the
  nearest N for a full update, N from config key 0xBF7F49A0
  (`AnimSys_ReadConfig` 0x82429AC0).
- Traced: at most **191** objects are prepared in one frame
  (`AnimSys_Prepare` 0x8242BA78) and at most **192** jobs are queued
  (`AnimSys_Frame` 0x8242C328).
- Traced: when the budget flag (0x8313452A) is on, the pose-evaluate job
  stops taking work once **1 ms** has been spent this frame, and the
  apply job once evaluate plus apply reach **5 ms** (`AnimJob_Evaluate`
  0x8242C970, `AnimJob_Apply` 0x8242CCC8). Each timing is clamped to
  50 ms (`AnimSys_ElapsedMs` 0x8242BA00).
- Traced: a sway joint is a damped spring: the object's acceleration
  times a gain times 0.033, clamped, drives it; its output is clamped to
  -1..1 and turned into a rotation about one axis or a slide
  (`SwayJoint_Step` 0x82424BB8, `SwayJoint_LocalTransform` 0x824249D8).
- Traced: while driving (Inferred: a car), the pad's byte 6 is the
  throttle (0x7D3B632C) and byte 7 the brake (0x0490757F), each / 255,
  and held bit 0x20000 the handbrake (Inferred from the game's button
  numbers: A forward, X reverse, left trigger); the left stick gives
  steering (0x3483DBF1) and its other axis
  (0x574220AC) through a **stick-to-circle remap** with a factor of
  √2, clamped to ±1 (`VehInputCtl_PostPadInput` 0x8242FCC0,
  `Pad_StickToCircle` 0x8242DED8). The helicopter mapping (0x824307C0)
  uses the same remap.
- The port moves every animated thing every frame, with no distance
  order or budget. Its pad scales the sticks into a circle, so a
  diagonal stick gives about 0.71 on each axis where the 360 gives up
  to 1; a car's steering is remapped as the 360's (`car_pad.rs`).

## The animation system (recovered code)

`AnimSys_Init` 0x82429BF0 builds the system: two jobs (`AnimJob_Evaluate`
0x8242C970, hash 0x305A13A0, and `AnimJob_Apply` 0x8242CCC8, hash
0xF25AC85B), six locks, and a memory pool. `AnimSys_Subscribe`
0x82429ED0 listens on eleven message queues as "PgSysAnimation";
`AnimSys_Unsubscribe` 0x8242A240 undoes it. `AnimSys_WriteCache`
0x82429E50 writes `animation_cache.txt`. `AnimCachePool_Ctor` 0x8242DC38
makes 30 cached entries of 0x1610 bytes.

`AnimSys_ReadConfig` 0x82429AC0 reads:

| Key | Into | Meaning |
|---|---|---|
| 0xE1ABAAD8 | 0x82B75FE4 | a switch (Open) |
| 0xBF7F49A0 | 0x8313453C | how many nearest objects get a full update |
| 0x408FD0AE | 0x83134540 | a number (Open) |
| five keys from 0x820B8000 | tables at 0x82F15C38, 0x3C bytes apart | up to five (distance, a, b) rows each (`AnimSys_ReadLodTable` 0x8242B8D8); the first row starts at distance 0 and the last is closed at the largest float |

Inferred: the five tables are level-of-detail bands by distance; what a
and b are is Open.

Each frame (`AnimSys_Frame` 0x8242C328):

1. `AnimSys_Prepare` 0x8242BA78 drains the queues
   (`AnimSys_DrainQueues` 0x8242AA38: play requests, sound events, and
   seven more, each passed to the object's animation components through
   store 0x83657D44).
2. With time passing, `AnimSys_Collect` 0x8242AFF8 adds each animated
   object's dt to its clock (+0x6C) and its squared distance to the
   camera to a list of at most 1,024, sorts it, and flags the nearest N
   (N from 0xBF7F49A0) with bit 0x20.
3. It walks the list and prepares each object flagged 0x40 or 0x80,
   at most 191 in a frame: it hands a pending pose to a rider's mount,
   runs the object's per-frame callbacks, re-resolves its animation set
   when the set changed, and pushes a job.
4. It allocates the frame's pose buffers (0xC0000 bytes, four sets of
   32 blocks of 0x1800) and queues up to 192 jobs.

`AnimJob_Evaluate` samples an object's animation at its clock and clears
the clock. `AnimJob_Apply` rebuilds the object's pose from the bind pose,
lets each animation component add to it, and writes the result to the
bones. Both skip their work once the budget is spent (above).

## Poses, skeletons and bone masks (recovered code)

- A skeleton has a bind pose (one 0x20-byte rotation and position per
  bone) and a bone table of 0xB0-byte records with parent, first child
  and next sibling (+4, +6, +8). `Skeleton_BoneName` 0x82429630,
  `Skeleton_BoneParent` 0x82429640, `BoneMap_Build` 0x82429810 (a hash
  from bone name to index), `Skeleton_BlobSize` 0x824299C0.
- A pose (`Pose_Copy` 0x82426978, `Pose_ResetToBind` 0x82426C88,
  `Pose_ToWorld` 0x82426C30) holds the bones' local transforms and five
  bit masks. Bones are set and read by name (`Pose_SetBoneByName`
  0x82426EE0, `Pose_BoneWorldByName` 0x82426FA8, `Pose_BindBoneByName`
  0x82427018, `Pose_BoneParentByName` 0x824270A8).
- The masks say which bones physics drives: `PoseMask_SetSubtree`
  0x82427110 and `PoseMask_Propagate` 0x82427300 walk a bone's children
  and siblings; `Ragdoll_SetBoneSubtree` 0x82427548 hands a bone (and,
  when asked, its subtree) to physics or back; `PoseMask_DrivingAncestor`
  0x82427640 finds the nearest driven bone above one.
- The ragdoll component (`RagdollComp_Dtor` 0x82427780, type 0x19) has
  `RagdollComp_SyncPose` 0x824280E0, which moves the physics rig to the
  pose. Its update (0x82427D30) calls `Ragdoll_BlendBodySpeeds`
  0x82429208 and `Ragdoll_LimitBodySpeeds` 0x82429048. Traced: the
  first moves each body's speed and direction halfway towards the
  group's average and caps it at 6 times a per-body value; the second
  caps each body at 6 times that value and scales it by a factor from
  0x8215E260 (Open). Inferred: the value is a body property read at
  +0xD0 of its shape (Open which).

## Sway joints (recovered code)

`SwayCtl_Ctor` 0x82424000 (made by 0x82418E40) builds a controller for a
model's swaying joints. `SwayCtl_Update` 0x824241D8 works out the
object's acceleration from its last positions and dt, then steps each
joint (`SwayJoint_Step` 0x82424BB8):

- drive = acceleration x gain (+0x20) x 0.033, clamped to ±limit (+0x24);
- the joint's speed is damped by +0x18 and +0x1C and held under +0x28;
- the output is clamped to -1..1.

`SwayJoint_LocalTransform` 0x824249D8 turns the output into a rotation
about X, Y or Z, or a slide, by the joint's axis byte (+0x2D), with its
range mapped through low, middle and high values
(`SwayJoint_RemapRange` 0x82424DE8). Inferred: antennas, aerials and
similar parts that bob as a vehicle moves; which models use it is Open.

Animation curve sets (`AnimCurveSet_Load` 0x82425110) are chunks tagged
MINF, TRCK and MANM; `AnimCurve_Sample` 0x82425698 interpolates a track.

## The driving pad (recovered code)

`VehInputCtl_PostPadInput` 0x8242FCC0 is the player controller's input
step while driving (it overrides the on-foot update 0x8242E7A0 in the
same class). Buttons are the game's own numbers (1-4 d-pad, 5-8 Y A X
B, 9-16 stick directions, 17 left trigger), as in the pause screen's
layout (`pad.rs`); the controller keeps a pressure byte per button and a
held bit per button. Inferred from that numbering: bit 0x40 and byte 6
are A, bit 0x80 and byte 7 are X, bit 0x20000 is the left trigger. When
the vehicle is not under script control:

| Input | Control | Value |
|---|---|---|
| right stick, two axes | 0x4BD465C7, 0x574220AC on queue 0x831BAAE0 | x 0.5 (Inferred: the look) |
| button 6 (A) | 0x7D3B632C (throttle) | its byte / 255 |
| button 7 (X) | 0x0490757F (brake, reverse) | its byte / 255 |
| button 17 (left trigger) held | 0x37086E0A (handbrake) | 1 or 0 |
| left stick across | 0x3483DBF1 (steering) | remapped, ±1 |
| left stick along | 0x574220AC | remapped, ±1 |
| A minus X | 0x35924710 on queue 0x831BAAE0 | (Inferred: tells the camera which way she drives) |

When the vehicle has a mounted weapon of kind 8 it also posts the
weapon's aim at strength 0.5 (queue 0x8320BCF8).

`Pad_StickToCircle` 0x8242DED8 takes a stick's radius r and angle, and
gives each axis as `(1 - r) x axis + r x √2 x` the sine or cosine of the
angle (from the 8,192-entry table), clamped to ±1. Traced: the parts.
Inferred: it stretches a round stick so that a diagonal reaches full
deflection on both axes.

`VehInputCtl_OnEnter` 0x8242FC48 posts 0x6C5F1491 = 1 on entering.
`MountedGun_PickNext` 0x8242E528 picks the next seat of a mounted
weapon to move to: the next seat number above the current one (below
10), else the lowest; in a network game it skips seats already taken.

## The port today

| What | 360 | Rust |
|---|---|---|
| Who animates | the nearest N of up to 1,024, at most 191 a frame | every animated object, every frame |
| Time budget | 1 ms evaluate, 5 ms with apply, when on | none |
| Sway joints | damped spring per joint, gain x 0.033 | none found |
| Stick shape while driving a car | remapped to reach ±1 on diagonals (√2) | the same for the steering (`car_pad.rs`) |
| Throttle and brake | A and X, byte / 255; left trigger handbrake | the same buttons (`pad.rs` layout) |

## Port checklist

1. Done (`car_pad.rs`): steer a car from the left stick through the
   stick-to-circle remap (√2, clamped to ±1). The buttons
   (A forward, X reverse, left trigger handbrake) already match.
2. Add sway joints: per joint, drive = acceleration x gain x 0.033
   clamped to the limit, damped, output -1..1, as a rotation or slide.
3. When the port has many animated people, update the nearest N fully
   (N from config 0xBF7F49A0) and cap the work per frame.
4. In the ragdoll, move each body's speed halfway to the group average
   and cap it at 6 times its body value.

## Measurement

Coverage: 91 functions named (tag `animsys-2026-12-02`), all new:
6,538 to 6,629 of 38,832 functions (16.84% to 17.07%).

For the port: with a pad, hold the left stick at a diagonal in a car and
log the steering value (360: up to 1; port today: about 0.71).

## Still open

- The values of config keys 0xBF7F49A0, 0xE1ABAAD8 and 0x408FD0AE, and
  of the five distance tables.
- Which models have sway joints.
- The body value at +0xD0 used by the ragdoll speed cap.
- The VMX functions (0x824243C0, 0x824266E0, 0x824296C0).
