# Roads and junctions: how traffic finds its way

How the 360 program reads the road network: the runtime junction record,
how a car passes a junction (lights, queues, turn arms), the route graph,
the road cursor that picks the next road and lane, the lane counters, and
what happens when a road is destroyed. These are the readers of the
`Road`, `RoadIntersection`, `LaneData`, `RtRoadIntersection` and
`PopulationDynamicRoad` tables ([components.md](components.md)).
Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02). The traffic that drives these roads is ported in
`crates/m2-alpha/src/roads.rs` and `crates/m2-engine/src/road_*.rs`; its
spawning and driving are in [ai-driving.md](ai-driving.md).

## Summary

- A **junction** is an entity with a `RoadIntersection` record that lists
  up to six roads (its arms) and an offset for each. When it is first
  needed, the program builds a runtime record for it (`RtRoadIntersection`,
  196 bytes): each arm's position, heading and road, which arms may
  run together, and the arm count.
- Each **traffic controller** entity (a stop sign, traffic light or yield
  piece, from its `PopulationFlow` record) registers with the nearest
  junction and runs one of four modes: **stop sign** (1, claims the
  road), **lights** (2), a **single-file yield queue** (3), or **turn
  arms** (4, falls back to 3). Cars obey the controller.
- Light junctions run a 30 s four-phase cycle alternating odd and even
  arms: 10 s go and 5 s amber for each pair (Traced timing; that signals
  0 and 2 are go and amber is Inferred).
- Routes are planned on a **graph** of roads with an open lane and the
  junctions that join them; a road's cost is its type's weight.
- A car at a road's end picks the next road through the junction (a 0.2
  chance to turn when turning is allowed) and a lane there.
- A **destroyed road** closes all its lanes and both end junctions are
  rebuilt (Traced; Inferred: this is how blown bridges stop traffic).

## The runtime junction (Traced, 0x8223D608)

`RtJunction_Build` makes the record for a junction entity:

- Every arm starts at the junction's own position, with no road.
- For each of the six `RoadIntersection` slots that names a road, the arm
  takes the slot's offset turned into world space, its heading (the
  offset's direction), and the road. Slots are matched to fixed arm
  positions through a table at 0x82DE8B00, so the arms keep their order.
- The **hint** rows (`RoadIntersectionHint` 0x8365421C) say, for each arm,
  which other arms are reachable (four flags per arm). From them each arm
  gets a bit mask of the arms it may run with (+0x64). A junction with one
  arm gets mask 1.
- The arm count goes to +0x48 (at most 6).
- For each object attached to the junction, `RtJunction_MarkLevelArms`
  (0x8223D458) marks (+0x7C) the arms within 2.0 m of the highest arm's
  height. If that object's value in table 0x83651338 is above 0, the
  marks are cleared instead (Inferred: a junction on a slope or a bridge
  ramp; what the attachment is, Open).
- Last, `RtJunction_FindArmRoads` (0x8223DBA0) looks up the road found
  at each arm's position (0x82233A30, already cited by the port) and stores
  its id (+0x94).

`RtJunction_Create` (0x82262C60) builds and stores one; it does nothing
while byte 0x82DE698F is set. `RtJunction_ArmByTurn` (0x8223D2C8) gives
the arm a turn leads to from an arm, skipping marked arms; -1 when none.

`RtJunction_ArmBlocked` (0x8223DC58) returns true for a road whose type
(resource kind 0xBCFE6314) is not 2 or 4. For the others it reads the
lane kinds and which end of the road this junction is, and checks the
road's lane links (0x822B8310). Inferred: it says whether the arm's road
can't be driven into from here; the details of the lane test are Open.

## Passing a junction (Traced, 0x82234778)

The junction user is a **traffic controller**, not a car (corrected
2026-12-02 from the junction port). `JunctionUser_Add` (0x823FFF88) makes
one 0x5C-byte record (`RtFlowControl`, table 0x83657774, keyed 0x8365778C)
for each entity whose `PopulationFlow` component (0x83654608) has a
non-zero `FlowControlTypeEnum`, copying that value in as the mode (+0x14).
`JunctionUser_Remove` (0x82400028) leaves the junction and deletes the
record. The enum and the modes below line up: None 0 (no record),
StopSign 1, TrafficLight 2, Yield 3, YieldT 4. In `vz.wad` (From samples)
the 46 cross pieces are Yield, the 41 T pieces YieldT, 4 traffic-light
props TrafficLight, 3 stop-sign props StopSign, and the 12 layer records
None.

Record fields: back-off timer (+0), claimed road (+4), controller entity
(+8), state (+0x10), mode (+0x14), entry arm (+0x18), last signal (+0x1C)
and a queue of up to nine cars waiting (+0x20..+0x40). The 40 m search
below uses the controller entity's position. Drivers find a controller
through the road-claim table (0x822B81A0) and obey it in 0x822B9210
(Traced by the porting thread; not re-read here).

`JunctionUser_Update` runs per controller:

| State | What happens |
|---|---|
| -1 | Count the back-off down; at 0 go to state 0. |
| 0 | Find a junction (`JunctionUser_FindJunction` 0x82234D00) and enter it (`JunctionUser_Enter` 0x82235B88). On failure, back off for a time that grows by one each failure from 10 to 30 (frames, Inferred) and wraps back to 10. |
| 1 | If the road under the controller is no longer drivable (type 2 or 4), leave the junction (`JunctionUser_Leave` 0x822345B0) and go to state 0. Otherwise act by mode (below). |

**Finding the junction.** Of the runtime junctions within 40 m (squared
distance under 1,600), up to 16 are collected and the nearest is taken
(0x82234FF0). If that junction has no runtime record yet, one is built.

**Entering** by mode:

- **Mode 1, StopSign:** claim the road only (table 0x836576F8, controller as key). Stop signs never take effect on the 360: the road they would claim is never set (found by the junction port, #992; not re-read here).
- **Mode 2, TrafficLight** (`JunctionUser_EnterLights` 0x82235958): pick the
  entry arm (`JunctionUser_PickEntryArm` 0x822354B0, the arm most in line
  with the controller's heading, better than -2.0), drop other claims on the
  arms (0x82235750), claim the junction, and create its light record
  (0x836577D8) or add one user to it.
- **Mode 3, Yield (queue); mode 4, YieldT (turn arms)** (`JunctionUser_EnterQueue`
  0x82235AB0): mode 4 first finds the left, straight and right arms
  (`JunctionUser_PickArms` 0x822352A8) and falls back to mode 3 if any is
  missing. Then the controller claims every arm road of the junction.

**Each frame in state 1:**

- **Lights** (`JunctionUser_ReadLight` 0x82235128): the light's phase
  (record +8, 0 to 3) and whether the controller's entry arm is odd or even give
  its signal. Odd arms: phase 0 gives signal 0, phase 1 gives 2, phases 2
  and 3 give 1. Even arms: phase 2 gives 0, phase 3 gives 2, phases 0 and
  1 give 1. When the signal changes, the controller entity gets message 0x6619CF60
  with 0xB2CCCC51 (signal 0), 0xBD6303F1 (1) or 0x2D7ED520 (2).
  Inferred: 0 is green, 2 amber, 1 red.
- **Queue:** the first car in the queue is kept while
  `JunctionUser_StillQueued` (0x82234688) holds: within 30 m, and either
  within 10 m or that car's facing points back toward the controller (its
  forward dotted with the offset from the controller to it is 0 or less). Otherwise it is dropped and the queue
  moves up.
- **Turn arms:** the same test for the cars held for the left and
  straight arms, each refilled from the next slot when it clears.

**Leaving** (`JunctionUser_Leave`): drops the claims; for lights, takes
one user off the light record and frees it at 0.

### The light timer (Traced, `RtFlowCycleTimer`)

The light record lives in the `RtFlowCycleTimer` table (0x836577C0,
68-byte records). Fields: time (+0), cycle length (+4), current phase
(+8), phase count (+0xC), users (+0x10), and the end time of each phase
from +0x14. A junction's first light controller creates one with cycle 30.0,
4 phases ending at 10.0, 15.0, 25.0 and 30.0, and 1 user.

The component update (0x8240ADF8, run every frame from the frame update
0x8221E340 with the frame time in seconds) advances every timer:

1. Add the frame time to the time.
2. If the cycle length is not 0 and the time is past it, take the cycle
   off (repeatedly) and go back to phase 0.
3. While the time is past the current phase's end and phases remain,
   step to the next phase.

So a light cycles every **30 s**: phase 0 for the first 10 s, phase 1
for 5 s, phase 2 for 10 s and phase 3 for 5 s. With the arm mapping
above, the odd arms get 10 s of signal 0 and 5 s of signal 2, then 15 s
of signal 1, while the even arms run the opposite half. The timer starts
when the junction's first light controller registers with it (confirmed
by the junction port, #992), not on a car's arrival.
Each junction has its own timer, so two junctions are not in step.

The same update then runs every junction controller (`JunctionUser_Update`, on
table 0x8365778C) with the frame time.

## Junctions near the player (Traced, 0x822336C8)

`Junction_UpdateActive` keeps two lists of junctions. A junction is near
when a player position is inside its box: the junction type's box
(+0x34..+0x40) widened by 100 m, or 200 m when its +0x45 flag is set
(`Junction_IsNearPlayer` 0x822340B8, `Junction_BoxHasPlayer` 0x82234528).
A junction coming near streams in its two objects (+0x2C, +0x30); one
going away releases them (`Junction_ReleaseProps` 0x82233E48). When
anything moved, the arm-road lookups of every runtime junction are
refreshed, up to 10 per frame.

## Routes (Traced, 0x8225E9A0)

`RoadGraph_Build` makes the route graph:

- **Edges:** every `Road` whose type resource loads and that has an open
  lane (`Road_HasOpenLane` 0x8225F1B0: any of its four `LaneData` strips
  of kind 0). The edge keeps the road, its two end junctions (record +8
  and +0xC) and a cost from the road type (+0x38) in both directions.
  The index goes to `SysPathRoadIndex` (0x83658208).
- **Nodes:** every junction with at least one road with an open lane, with
  its position and its four first road slots.
- `RoadGraph_SetEdgeCost` (0x8225F9B8) gives an edge its type's cost, or,
  for a link with no road, the distance between the two junctions.

`Road_NearestPoint` (0x8225FC00) finds the point of a road's polyline
nearest to a position, measured as |dx| + |dz|. `Road_AppendPoints`
(0x8225FE90) adds the polyline points between two positions to a path,
in either direction; with no road it adds the two positions.

## The road cursor (Traced)

A driving car keeps a cursor: road (+0), fraction along it (+4), lane
(signed byte +0xC) and direction (signed byte +0xE).

- `RoadCursor_Project` (0x822FF9E8): how far along its road a point is,
  clamped to 0..1.
- `RoadCursor_PickLane` (0x822FFBB8): first moves the fraction one lane
  step (0.2 per direction unit). Then it tries up to 10 random lanes for one
  of kind 0 or 1, with a random direction (even odds).
- `RoadCursor_NextRoad` (0x822FF590): at the end of a road, finds the
  junction there (building its runtime record if needed). When 0x822FF408
  allows a turn, a 0.2 chance decides it; that and the side of the car's
  lane choose one of two orders of three turns to try. A turn is taken
  when it reaches an arm (`RtJunction_ArmByTurn`) whose road can be
  entered (0x823059A0) and has a lane of kind 1, looked for first at the
  car's own lane number, then lanes 3, 2, 1 and 0. The new direction
  depends on which end of the new road the junction is; the fraction
  starts at 0 or 1 to match. With no junction or no arm, the car turns
  round on the same road.
- `RtJunction_TurnPath` (0x822E4D48) lays out the points of a turn
  through the junction, from the entry lane's offset to the exit lane's
  (`Lane_Offset` 0x822E5308: half the strip's width plus its start). A
  U-turn gets four points; a sharp turn two, through a point half way;
  a gentle turn one corner point.

## Lane counters and the road manager (Traced)

The road manager (0x83453DF4) keeps, per active road, how many cars use
each lane: `RoadMgr_AddCar` (0x82267148) and `RoadMgr_RemoveCar`
(0x82267040) count by lane index (-3 to 3) and by lane kind (0 and 1).
A road is on the active list while it has any lane not of kind 2 or 3
(`RoadMgr_ActivateRoad` 0x82267848). An empty road leaves it
(`RoadMgr_DeactivateRoad` 0x82267A20). Roads join and leave the manager
as they load (`Road_OnLoad` 0x82401828) and unload (`Road_OnUnload`
0x82401788).

`RoadMgr_OnRoadAdded` (0x82267530) handles a new **dynamic** road
(`PopulationDynamicRoad` kind 2); see "Dynamic roads" below.
`RoadMgr_MakeJunction` (0x82267CB8) creates a junction entity at a point
for that.
`Road_JunctionWith` (0x82267E00) tells which end of a road shares a
junction with another road.

`Road_Bounds` (0x82267358): a road's x/z box from its record's two
corners (+0x10 and +0x1C), or 1 m round its position when it has none.

## When a road is destroyed (Traced, 0x82263058)

`RoadMgr_OnObjectGone` reads the object events (queue 0x831B21C0) each
road-manager update. They are posted when an object dies: a vehicle's
death (0x82289F40), lethal damage that swaps in an object's wreck model
(0x8222DF18, which also sets its health to 0), and a kill sent to an
object without health (0x824AF290, 0x824B2F10; each posts once, marking
bit 0x80 of +0x1A of the object's record in 0x8365808C). For a
`PopulationDynamicRoad` row of kind 0 (Overpass) it marks the level arms
of the junction it is attached to (0x8223D458). For kind 2 (Road) with a
road built, it sets all four lanes to kind 3 (`Road_CloseLanes`
0x82267B38), takes the road off the active list, and both end junctions
close the lanes of all their roads and rebuild (`Junction_CloseArms`
0x82267BD0).

## Dynamic roads (Traced, 2026-12-02)

The `PopulationDynamicRoad` rows are the bridge and elevated-freeway
pieces: in vz.wad's template database 17 templates, all kind 2 (Road),
and 133 pieces placed from them (From samples). Each update the road
manager (0x822639A0) hands the pieces queued at 0x82DBED80 to
`RoadMgr_OnRoadAdded` (`RoadMgr_AddPending` 0x82267738). A piece with a
`Road` record only joins the active list. The others get a road built
from their `RoadIntersection` (six road slots; slot i is an **arm** when
its word at +0x64 + 4i is not 0, its end point at +0x1C + 12i) and their
`IntersectionToIntersection` (the neighbouring pieces):

- **Both neighbours** (0x82268FF8) or **one** (0x82269420): the piece's
  model is searched for the road nodes listed at 0x820BB2F8 (13 name
  hashes, in order, up to the first missing; 0x82268078, which also
  moves the ends 4 m in and adds a middle point to a two-node path).
  With such a path the arms nearest its first and last node are the two
  ends (0x822688C0), and every slot road other than the two ends' is
  closed then and there (0x82268DB0: lanes kind 3, the far junction's
  hint rows cut). Without one, both neighbours take the first two arms;
  one neighbour takes the end whose slot holds the first road, and the
  first other arm.
- **None** (0x82269718): the first two slot roads, on the first two arms.

An end's **rank** (its arm's place among the arms) picks its road: the
road in that slot, joined by a new junction (`RoadMgr_MakeJunction`,
holding the road, then the piece; the road's end that named the piece
now names the junction, 0x82268838), or, with that slot empty, the
neighbour (0x82267EF0: a new junction of neighbour and piece, unless the
neighbour's road already shares one). Which neighbour goes to which end
comes from 0x8223F618 (Open). The piece's own road record is then
written (0x82268620) and it joins the active list. When the piece dies,
both its end junctions close their roads (above): the piece's own, and
the road or neighbour at each end.

## Compared with the port

The port drives its traffic along roads and picks turns at junctions
(`crates/m2-alpha/src/roads.rs`). It notes as not ported: "junctions'
stop lines and flow control". This page supplies that part: the junction
controller states, the four control modes, the 30 s light cycle and the queue
distances (30 m, 10 m). The port also has no route graph costs and no lane
counters. All are in the port checklist sent with this page. Dynamic
roads are ported in `crates/m2-engine/src/dynamic_road.rs`: each piece's
two ends are built as above, the roads its build closes are closed at
load, and a piece destroyed (an island object brought down, or a state
layer's prop wrecked) closes its road and the roads at its ends
(`RoadTraffic::objects_gone`).

Checked again on 2026-12-18 against the 360 program (Traced): the light
round (30 s, phases ending at 10, 15, 25 and 30 s, 0x82235958), the 40 m
reach and 16-junction cap (0x82234D00, 0x82234FF0), the 30 m and 10 m
queue test (0x82234688) and the 0.2 turn chance (0x822FF590, only when
0x822FF408 allows a turn). The light speeds in 0x822B9210:

| Signal | To the road's end | Speed |
|---|---|---|
| Amber | any | stop |
| Red | under 6 m | stop |
| Red | under 15 m | at most 2 m/s |
| Red | under 18 m | at most a quarter |
| Red | under 20 m | at most half |
| Green | any | as asked |

The caller (0x822B9440) skips the light when something blocks the car
or the car-ahead rule sets its speed. The 360 measures these distances
as a share of the road's length, a share over 0.9 taken as 0.75, so the
limits shrink on short roads; the port measures metres.

The queue that a dynamic road's going reads (0x831B21C0) is written by
the death handler (0x82289F40), the wreck-model swap (0x8222DF18) and
0x824AF290 and 0x824B2F10 (Inferred: network). A script kill arrives as
a death. From the PC data: `_cumana_bridge_midA` has 500 health and is
not invincible, but its damage table gives rockets, grenades, tank
shells and AT missiles nothing; C4, the bombs and the strikes hurt it.

The `--junctions` check (`crates/m2-alpha/src/main.rs`) plays this out:
a lit junction holding cars, then a placed bridge piece dying through
the island's destroyed objects, its roads closing, and the cars coming
to the junction its roads meet taking another way.

## Open

- Answered 2026-12-02: the control mode is the controller entity's
  `PopulationFlow` `FlowControlTypeEnum` (see Passing a junction).
- What lane kinds 0 and 1 mean exactly. Open lanes for the route graph are
  kind 0, while the cursor takes kind 1 at a junction and 0 or 1 when
  changing lanes. The port drives kind 0.
- What the attachment whose 0x83651338 value clears the level marks is.
- How 0x8223F618 pairs a dynamic road's two neighbours with its ends.
- The lane and box the 360 builds along a dynamic road (0x82268620).
- Whether a building brought down through the death queue (0x831AD128)
  also posts the object event; the port takes any destroyed object as
  one.
- The `ModelName` readers are mapped in [components.md](components.md).

## Who controls a junction (Traced, 2026-12-02)

The "junction user" records are not per car. They are the
`RtFlowControl` component (table 0x8365778C), made by 0x823FFF88 for
each entity whose `PopulationFlow` component's first field
(`FlowControlTypeEnum`: None 0, StopSign 1, TrafficLight 2, Yield 3,
YieldT 4) is not None; 0x82400028 drops it. That field is the mode. The
40 m junction search is from the control entity's own place. A driver
finds the control through the road-claim table (0x822B81A0: a claim on
the road it is on whose junction is the one ahead) and obeys it in
0x822B9210. The light timer starts when the junction's first light
enters, not when a car arrives.

From samples (vz.wad's template database): 46 road cross pieces are
Yield, 41 T pieces YieldT, 4 traffic-light props TrafficLight and 3
stop-sign props StopSign; the layers' own 12 records are all None. A
StopSign never enters (its road is never set), so it controls nothing.

The port: `crates/m2-engine/src/flow_control.rs`.

