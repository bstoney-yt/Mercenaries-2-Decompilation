# The road follower, the driver's player check and the mind's set-up

This page covers the uncited functions of 0x822B8000-0x822BFFFF of the
Xbox 360 program:

- the **road follower** that an AI car keeps: which junction arms it can
  take, which lane it is in, the window it steers through, its reset;
- the driver's check for a **player standing in the way**;
- a 16-entry memory of **what blocked** a person;
- the **mind's constructor**, its eye points and its move speed.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `roadfol-2026-12-02`). Road driving is in
[ai-driving.md](ai-driving.md); junctions in [roads.md](roads.md).

## Summary

- Traced: **a player in the way** (`RoadDriver_PlayerInWay` 0x822B8AA8).
  For each player whose object is not riding this vehicle, the driver
  sees them in the way when they are:
  - closer than **2 m**; or
  - closer than **6 m** and more than 0.9 along the car's heading
    (the cosine of the angle off it); or
  - closer than **7 m** and more than 0.8 along it.
- Traced: **arms a car may take** (`RoadFollower_ScanArms` 0x822B9828).
  For each of a junction's 6 arms, `RoadFollower_ArmLaneMask` 0x822B96B0
  marks which of the arm road's 4 lanes are of the car's lane kind (bits
  1, 2, 4, 8, count in bits 16+), plus 0x200 / 0x400 when the road
  starts / ends at this junction. An arm counts (+0x310) when its road
  is flagged 4, its faction mask matches the driver's (0x20, civilians,
  when the driver has none), it is not the road the car is on, and
  `RtJunction_ArmBlocked` says no. Lane kind 3 drivers skip the scan.
- Traced: **where in the lane** (`RoadFollower_LaneState` 0x822BA4B8)
  sets the follower's state (+0x1BB): 2 at a road's ends (progress
  within 0.0001 of 0 or 1), 1 within the lane, 3 on the wrong side, 4
  and 5 outside the lane's two edges; and the lane it is in (+0x33C).
- Traced: **the steering window** (`RoadFollower_UpdateWindow`
  0x822BA6D8) spans **1.5 m** either side of the car's progress (as a
  fraction of the road's length), held to 0..1.
- Traced: **reset** (`RoadFollower_Reset` 0x822BB170) picks a value
  from the five-entry table 0x82B77EF4 (the same table as the path
  follower in [ai-state-tree.md](ai-state-tree.md)), a side offset of
  `(0.5 - random) × 2.25` (±1.125) and a number 0 to 99.
- Traced: **eye points**. `Mind_EyePoint` 0x822BE050 is **1.3 m** above
  the person's position. `Mind_EyePointStance` 0x822BE0C0 is **0.6 m**
  in stance 1 or 2 (Inferred: crouched or prone, see
  [ai-world-state.md](ai-world-state.md)) and 1.3 m otherwise.
- Traced: **block memory** (`BlockMemory_Add` 0x822BB4E0): up to **16**
  things that blocked a person, each of kind 1 (a direction) or 2 (an
  object), at strength **5** when added or seen again. When full, the
  weakest goes (`BlockMemory_FindWeakest` 0x822BB360). A direction
  matches an entry when their dot is above **0.98**, or **0.9962** for
  the same object (`BlockMemory_Find` 0x822BB438).
- The port: `road_driver.rs` has no player-in-way check of this shape.
  `ai_cover.rs` uses a 1.3 m eye, but the soldier code in `npc.rs` uses
  1.6 m and has no 0.6 m crouched eye.

## The road follower (recovered code)

- `RoadFollower_LoadRoute` 0x822B9C90 reads the route component
  (0x83657464; makes it if missing), builds the junction's runtime record
  if needed (`RtJunction_Create`), copies it (`RtJunction_CopyRecord`
  0x822B9E68, 0xC4 bytes) and scans its arms.
- `RoadFollower_FirstOtherArm` 0x822B8010 and `RoadFollower_ArmForTurn`
  0x822B80D8 find an arm with lanes of the car's kind, other than the
  car's road, or by turn.
- `RoadFollower_UpdateVelocity` 0x822BA0B8 takes the velocity from the
  vehicle's controller (kind 2) or the mind's own, and the speed along
  the road (+0x1C).
- `RoadFollower_LaneTarget` 0x822BA8C8 and `RoadFollower_ProjectOnWindow`
  0x822BAA28 give the lane's centre point and a point's place in the
  window.
- `RoadFollower_Release` 0x822BAD98 puts the vehicle back on the road
  (`Vehicle_PutOnRoad`) and clears the route component.
- `Math_SmoothStep` 0x822BAE20: `3t² - 2t³`.

## The mind (recovered code)

- `Mind_Ctor` 0x822BD478 sets a mind's defaults, among them 2.0 (three
  fields), 0.6, 0.9, 0.2, 0.5 and 0.4 at +0x32C..+0x35C (Open: which is
  which).
- `Mind_FreeParts` 0x822BDDF8 frees its parts; `PathRequest_Release`
  0x822BDE70 returns path requests to their pool;
  `AiTimedEntry_Delete` 0x822BC820 leaves the list at 0x831342A8+0x11400.
- `Mind_InitMoveSpeed` 0x822BE918 takes the body's speed times the
  gait's factor (+0x3B0 table), and flags running when the factor is
  over **1.65**.
- `Mind_BetweenPoints` 0x822BE148: whether a point lies between the
  person's last place (+0x50C) and now (the two directions to it point
  opposite ways).
- `Mind_ReleaseVehicleSlot` 0x822BCB08 gives back the mind's claim on a
  vehicle seat.
- `LookAt_TickFaceViewer` 0x822BAE40: for look kinds 0xB00CF020 and
  0x74DC4E1B, turns the person to the nearest viewer when more than 0.05
  off, and counts the look's time down.
- `Percept_SnapPosition` 0x822BB118 copies an object's place into a
  percept and flags it.
- Five deleting destructors for two base classes (`MoverBaseA_*`,
  `MoverBaseB_*`; vtables 0x820D2F70, 0x820D2F80).

## The port today

| What | 360 | Rust |
|---|---|---|
| Player in the car's way | 2 m, or 6 m at 0.9 / 7 m at 0.8 ahead | not this check |
| Eye height | 1.3 m; 0.6 m crouched or prone | 1.3 m (cover), 1.6 m (soldiers) |
| Block memory | 16, strength 5, match at 0.98 / 0.9962 | none |
| Road follower side offset | ±1.125 m at random | not checked |

## Port checklist

1. Have a road driver treat a player as in the way within 2 m, or
   within 6 m at more than 0.9 ahead, or 7 m at more than 0.8.
2. Use a 1.3 m eye for standing people and 0.6 m for crouched or prone.
3. Give each road follower a random side offset of ±1.125 m.

## Measurement

Coverage: 35 functions newly cited (all named, tag
`roadfol-2026-12-02`): 7,791 to 7,826 of 38,832 functions (20.06% to
20.15%).

For the port: walk in front of a moving AI car at 5 m, 30° off its
heading, and log whether it reacts (360: yes, since cos 30° ≈ 0.87 is
above 0.8 within 7 m).

## Still open

- What table 0x82B77EF4's values are for.
- Which of `Mind_Ctor`'s defaults is which.
- The two look kinds `LookAt_TickFaceViewer` serves.
