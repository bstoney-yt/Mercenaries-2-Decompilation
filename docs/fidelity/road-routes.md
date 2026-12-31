# Road routes, the new-vehicle fade, camera probes and dynamic roads

This page covers the uncited functions of 0x82260000-0x82270000 of the
Xbox 360 program, the middle of the population and road code between
[roads.md](roads.md) and the population upkeep the port already follows
(`m2-engine` `road_population.rs`, `road_ring.rs`):

- the **road route search**, an A* over the road graph, and the points
  it lays along the roads;
- the **fade-in** of a newly placed vehicle;
- the **camera probes** that look for junctions ahead of each viewer,
  and the people and vehicle **spawn timers**;
- **dynamic roads** built from a model's hardpoints, and the road
  registry a driving vehicle is put in;
- a few neighbours: the population's event reader and reset, the pad
  rumble slots and the Xbox save dialog's steps (named only).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `roadroute-2026-12-02`).

## Summary

- Traced: a **route** between two points (`RoadRoute_Begin` 0x822607B0,
  `RoadRoute_Search` 0x82260A68) is an A* over the road graph's junctions
  (at most **1,200**), with the open list a binary heap ordered by cost so
  far plus the **|dx| + |dz|** distance to the goal junction. A route is
  kept, not searched again, while both ends have moved less than **1 m**.
  The way back from the goal takes, between each pair of junctions, the
  cheapest road joining them (`RoadRoute_TraceBack` 0x82260F70); the
  first and last roads are then swapped for the road at that junction
  that passes nearest the end point (`RoadRoute_PickEndRoad`
  0x822612B0). `RoadRoute_BuildPoints` 0x82260330 lays the roads'
  polyline points end to end (`Road_AppendPoints`).
- Inferred: this is the **GPS route**. Its one caller found (0x8243E780)
  routes from the player's position to a destination and keeps the route
  on the player slot (+0x37C); 0x82260278 hands the points to the PDA
  widget that `SetPlayerPDAWidget` names.
- Traced: a new vehicle **fades in over 0.75 s** (`SpawnFade_Start`
  0x82261BF0, `SpawnFade_Update` 0x82261F28, at most 128 at once). The
  **vehicle's** model gets an opacity `p = 1 - left x 4/3` (+0x19C of the
  model); its **riders'** models get `p²` once p is past 0.5, and 0 until
  then. The vehicle's blob shadow gets its darkness times p⁴. The fade ends
  at once when the player is aboard. Only spawns that ask for it fade:
  traffic, the spawners and the helicopter waves ([below](#the-fade-in-recovered-code)).
  (Corrected 2026-12-31: this page had the vehicle and the riders the
  wrong way round.)
- Traced: each viewer has **probes ahead** of the camera
  (`ViewProbe_Far` 0x82265C58, `ViewProbe_Near` 0x822659F0). The far
  probe is `min(180, (1 - |forward.y|) x speed x 2.5)` m along the view,
  plus 1.5 x the velocity, swinging ±30° on a sine that steps 0.25 rad a
  call, at one of four ranges **100, 125, 175, 200 m** in turn; the near
  one is 50 m out, swinging ±20°. Each finds the junction within 40 m of
  its point and seeds the ring search there (200 m and 50 m).
- Traced: **spawn timers** per viewer, each restarting at a random
  negative time (−0.25 s x random, or −2 s / −1 s in the sparse mode):
  `SpawnTimer_Far` 0x8226A968 every 0.1 s at **62-70 m**;
  `SpawnTimer_Near` 0x8226AAD0 every 0.5 s at 8 m;
  `SpawnTimer_Cycle` 0x8226ABE8 every 0.5 s on a 50 m ring (30 m in the
  sparse mode), cycling four slots with values 10, 14, 16, 20. Inferred:
  the first two place **people** (they run on the second shortfall of the
  upkeep 0x82266090, the one the port does not take for vehicles) and
  are skipped for a viewer in a boat or flying faster than 15 m/s.
- Traced: a **dynamic road** is built from a model's hardpoints
  (`DynRoad_FromHardpoints` 0x82268078): up to 13 from one of five
  tables, at least 2; a two-point road gets a middle point; both ends
  are pushed **4 m** further out. Its ends join the nearest junction or a
  new one (`DynRoad_MakeJunction` 0x82267EF0); its box is 15 m wide
  (`DynRoad_SetBox` 0x82268620); points past ±8,192 m are refused
  (`DynRoad_CheckBounds` 0x82268370).
- The port: its routes are a grid search over the ground (`route.rs`),
  not the road graph; it has the spawn rings and, since 2026-12-31, the
  fade-in ([gaps/vehicle-fade-in.md](gaps/vehicle-fade-in.md)), but no
  camera probes of this form and no dynamic roads.

## The route search (recovered code)

The road graph (0x82F0EC8C; edges of 0x14 bytes from +0x10, junctions of
0x20 bytes from +0x13898 with a position and four road slots, see
[roads.md](roads.md)) is searched by a route object of 0x4FE0 bytes.

- `RoadRoute_Begin` 0x822607B0 takes a start and an end. When neither has
  moved 1 m it keeps the route. Otherwise it finds each end's road and
  nearest junction (0x8225F248, 0x8225F400), taking the road's far
  junction when the polyline is nearer than the junction (both measured
  |dx| + |dz|). Different junctions start a search: the start goes on the
  open list with cost 0.
- `RoadRoute_ScoreNode` 0x82260D88: cost so far = parent's + the edge's,
  estimate = |dx| + |dz| to the goal, score = both, parent recorded.
- `RoadRoute_OpenNode` 0x82260E40: a new junction joins the heap
  (`RoadRoute_HeapSiftUp` 0x82260D20); one already open whose new cost is
  lower is re-parented and moved up.
- `RoadRoute_Search` 0x82260A68: pops the best (`RoadRoute_HeapPop`
  0x82260BF8), closes it, remembers the closed junction nearest the goal,
  and opens each neighbour along a road open in that direction (an edge's
  +0xC or +0x10 cost not −1). It stops when the goal closes. With no way
  through it routes to the nearest junction it reached.
- `RoadRoute_TraceBack` 0x82260F70: walks the parents back, choosing for
  each step the cheapest of up to four roads joining the two junctions,
  and sums the total cost (+0x2C).

## The fade-in (recovered code)

`SpawnFade_Start` 0x82261BF0 adds a vehicle (table 0x82DBE860, 128
slots; list 0x82DBEA60) with 0.75 s left (0x820CAF1C). Its one caller,
0x823FCB98, makes an object's model as it wakes, and sets the new model's
opacity to 0. Each frame `SpawnFade_Update` takes off dt and works out
`p = 1 - left x 4/3` (0x820AD158). Then:

- the **riders'** models (those on the vehicle's seat links, 0x83653DF8)
  get `p²` if p is over 0.5 (0x820D9EDC), else 0, through
  `Vehicle_SetPlayerRiderValue` 0x82261CE8, which also says whether the
  player rides it;
- the **vehicle's** model gets p (+0x19C);
- the vehicle model's virtual +0x28 gets `base x p² x p²`, where `base` is
  the vehicle's `BlobShadow` darkness (component 0x83654EE0 +0x20, the
  value 0x823FCB98 gives the model at first); with no such component it is
  not called.

When the time is up or the player is aboard, `SpawnFade_Finish` 0x82261E80
sets the opacity of the vehicle and its riders to 1 and the shadow to its
base, and drops the entry; an entry whose model is gone is dropped too.
With all 128 slots taken, 0x823FCB98 still starts the model at 0, and
nothing brings it up.

**Which spawns ask.** `Template_Spawn` 0x82409B38 and 0x82409AA8 keep bit 2
of their flags in the object (byte +0x1B, bit 0), and 0x823FCB98 tests it.
Riders and other children (0x82408C30) are made without it. Every call was
read:

| Asks | Does not |
|---|---|
| Road traffic, 0x8226C2F0 | The layers' own objects, 0x823E6AB8 |
| The live spawners, 0x82243CA0 (people too) and 0x82244D40 | The pursuit's cars, boats, helicopters and men, 0x82239AD0 |
| Skirmish points, 0x8223BE08 | The scripts' spawns, 0x82336790, 0x82336E58, 0x82336490 |
| The scripts' helicopter waves, 0x8223AB38 | Rides, 0x822439C0, 0x82392AE8, 0x82392940 |

0x8244C2B8 passes the bit too; what it makes is **Open**. Nothing was found
that clears the bit, so such a vehicle fades in again each time it wakes
(**Inferred**). How a model whose opacity is under 1 is drawn is in
[lod.md](lod.md).

## Probes and timers (recovered code)

- `ViewFrustum_Copy` 0x822652A8 copies a viewer's frustum (0x114 bytes,
  table 0x8362BC24); the probes take its forward from the near and far
  planes' centres.
- `ViewProbe_NearestViewer` 0x82266388, `ViewProbe_NearestViewerDist`
  0x822664F8 and `ViewProbe_HeightAbove` 0x82266BA0 give the viewer
  nearest a point, its distance, and the height above it;
  `ViewProbe_InViewCone` 0x8226C078 says whether a point is within 90° of
  a viewer's heading.
- `Ground_HeightAt` 0x82265858 is the ground height at x, z: the height
  map, raised to a ray hit (0.05 m ray, list 0x82B7FF50) when higher.
- `PopTuning_Read` 0x8226E1A0 reads four tunables (hashes 0xEEDC0B39,
  0x66928DD2, 0x4A3EB66B, 0xEE093BDE; defaults 1.0, 0.5, 0 and 50). Open:
  what each tunes.

## Dynamic roads and the road registry (recovered code)

- `DynRoad_ThreePoints` 0x82268450 makes a three-point road from 10 % to
  90 % of the way between two hardpoints; `DynRoad_NearestEnds` 0x822688C0
  picks the nearest of six end slots to the road's two ends;
  `DynRoad_Connect` 0x82268C28 joins both ends and activates the road;
  `DynRoad_CloseOtherArms` 0x82268DB0 sets the other roads at those
  junctions to lane kind 3 and rebuilds them. These fill in the three
  builders left open on [roads.md](roads.md).
- `RoadReg_Add` 0x82265700 puts a vehicle in the road registry (store
  0x83657384) with its road, lane, direction and speed, and counts it on
  the lane (`RoadMgr_AddCar`); `RoadReg_Remove` 0x82265670 undoes it.
- `Vehicle_PutOnRoad` 0x8226A0E0 finds the road and lane at a vehicle
  (`Road_LaneAtPoint` 0x82269E10, within 50 m, or 150 m for one without a
  person component) and registers it; a driver with no brain gets the
  pedestrian brain.
- `SpawnRequest_Create` 0x8226C2F0 spawns a queued vehicle, marks it
  population-owned (flag 0x40 and key 0xF956736B), registers it and gives
  its riders brains.
- `Population_ReadEvents` 0x82262D68 reads queue 0x831C2498: kind 3
  drops a vehicle the player boards from the population lists; kind 7
  turns a driverless car's agent into a pedestrian (list 0x831342D8).
- `Junction_ScanArms` 0x82263F78 and `Junction_CollectBlockers`
  0x82264380 look for objects in a junction's arms (box queries up to
  256 hits); objects of five kinds, and props 0.2-3 m tall, go on a list.
  Inferred: things blocking traffic.

## The port today

| What | 360 | Rust |
|---|---|---|
| Routes for vehicles | A* over road junctions, cost by road type, \|dx\|+\|dz\| estimate | grid search over the ground (`route.rs`) |
| GPS route | road route from her to the destination; 0x82439930 searches it, 0x82260278 hands it to the map | ported (`m2-engine` `gps_route.rs`): the A*, the way back, the end roads, the roads' points, the trail and the map's lines; the edge cost is the road path's length (Inferred: its float +0x38, which `Mover_FollowRoute` 0x822C1240 takes 1 over as a fraction a metre). Not traced: the end trims in `RoadRoute_BuildPoints` (0x8243E500, 0x8225F338) |

**GPS graph on the PC data (measured 2026-12-12, `m2-engine` example
`gpsroute`; `GPS_NO_LINKS=1` for the first column).** The 360 joins the
road pieces with the `IntersectionToIntersection` records (0x8225F4B8,
203 on PC): a road already between the two entities becomes two-way,
otherwise a one-way link costing their distance (0x8225F8C0) is added.

| | roads only | with the links |
|---|---|---|
| Edges, nodes | 1,388, 1,138 | 1,491 + links, 1,138 + link points |
| Pieces (largest) | 84 (364, 247, 111) | 43 (991, 28, 23) |
| (0,0) to (2788,-384) | stops 5 roads in, 884 m of trail | reaches the goal: 42 roads, 7,587 m |
| (-1500,1200) to (2788,-384) | stops after 23 roads | reaches the goal: 47 roads, 8,019 m |
| (2000,2000) to (-2000,-1000) | stops after 53 roads | goal is in a 4-junction piece: stops at the reached junction nearest it (the 360's rule) |

**Open:** 70 junctions still sit within 5 m of one in another piece;
whether the 360 joins those some other way is not traced. The trail now
holds road points only (no straight leg to the destination).
| New vehicle | fades in over 0.75 s | the same, for traffic, the spawners and the helicopter waves (`m2-engine` `spawn_fade.rs`; 2026-12-31) |
| Spawn rings | seeded from probes 100-200 m ahead, ±30° | rings from the road she was last on (`roads.rs`, invented) |
| Dynamic roads | built from hardpoints, ends +4 m | not found |

## Port checklist

1. Done 2026-12-31: fade a new vehicle in over 0.75 s (opacity
   `p = 1 - left x 4/3`), its riders at p² past one half, ending at once
   when the player boards it.
2. Route AI vehicles over the road graph with A* (cost from the road
   type, |dx| + |dz| to the goal, at most 1,200 junctions), and replan
   only when an end moves 1 m.
3. Seed the spawn rings from the camera probes: `min(180, (1 - |fwd.y|)
   x speed x 2.5)` m ahead plus 1.5 x velocity, swinging ±30°, ranges
   100/125/175/200 m.

## Measurement

Coverage: 106 functions named (tag `roadroute-2026-12-02`), all new:
6,791 to 6,897 of 38,832 functions (17.49% to 17.76%).

For the port: count the frames between a traffic vehicle being placed and
reaching full opacity (360: 0.75 s). `--spawn-fade-check` reads it.

## Still open

- What 0x8244C2B8 makes (it asks for the fade).
- What the four `PopTuning_Read` values tune, and the cycle slots 10,
  14, 16, 20.
- Which hardpoint tables (0x820BB2F8) the five dynamic road kinds use.
- The rumble slots (0x8226F318) and the save dialog steps (0x8226F890)
  are named only.
