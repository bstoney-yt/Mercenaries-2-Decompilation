# Population density: passers-by, traffic and what a pursuit changes

Round 81 (2026-12-03). This page answers two questions about the Xbox 360
program:

- how many passers-by and road vehicles are kept round the player, where
  they come out, where they go, and the caps;
- what a pursuit sends and how fast, once a witness has reported the
  player to a faction at its lowest standing (-100).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given to these functions in the project's Ghidra database
(tag `r81`).

Related pages:

- road vehicles (rings, timers, fade-in): [road-routes.md](road-routes.md)
  and the port's `m2-engine` `road_population.rs`;
- the pedestrian brain: [civilians.md](civilians.md);
- the pursuit's clock and levels: [factions.md](factions.md);
- the pursuit's units once they are out:
  [pursuit-units-and-sm-instances.md](pursuit-units-and-sm-instances.md);
- the port's pursuit sends: `m2-alpha` `pursuers.rs` and `reinforce.rs`.

## Summary

- **One upkeep each frame.** `Population_Upkeep` 0x822639A0 runs the
  pursuit manager first, then the spawners, the zone counts, the
  despawn passes and the top-up. Traced.
- **How many.** The highest-priority density zone round each viewer gives
  the vehicles wanted (+0x24) and the people wanted (+0x28). Outside
  every zone it is 2 and 2. The top-up takes the largest over the viewers
  (`Population_ZoneCounts` 0x82233B88, `Population_TopUp` 0x82266090).
  Traced.
- **A pursuit stops the passers-by.** While a pursuit is active, the
  people wanted is 0, so no new passer-by comes out. The doubling of
  vehicles for a player in a vehicle is also skipped. Traced. **Gap:** the
  port keeps its walkers and doubles its traffic during a pursuit.
- **Passers-by come out close.** The far timer places them 62 to 70 m
  out every 0.1 s, and the near timer 8 m out every 0.5 s. At most 10 come
  out a frame, 2 per timer call. Traced; that these place people is
  Inferred from the people count that drives them.
- **Passers-by go close.** A person in the population is kept within
  50 m of the nearer viewer point. Beyond 100 m it is taken. Between the
  two it is taken only when no player can see a 2 m ball round it. Traced
  (that kind 0 is people is Inferred: vehicles are kinds 1 and 3).
  **Gap:** the port's walkers stand at fixed points along the roads.
- **Caps.** 512 pedestrian brains (civilians.md). At most 10 new
  vehicles and 10 new people a frame. At most 2 taken per despawn pass,
  and a rotating 20 checked a frame on the second list. Traced.
- **Pursuit sends are ported.** Each kind is topped up to the pursuit
  table's count, one per call. A kind then waits 5 s. Which kinds come
  depends on her state. The port already has this (`pursuers.rs`).

## How many are wanted

`Population_ZoneCounts` 0x82233B88. Traced.

- For each viewer (up to the viewer count at 0x831341D0) it takes the
  viewer's point: the camera, or a point ahead of it when the viewer is
  on foot.
- It walks the density zones (count 0x82DBCFBC) from the last. It keeps,
  per viewer, the zone of highest priority (+0x38) whose box (+0x10 to
  +0x1C) and outline (`Object_InVolumeXZ`) hold the point. Between zones
  of equal priority, the one whose edge is nearer wins.
- The viewer's vehicles wanted is the zone's +0x24, and its people wanted
  is the zone's +0x28. With no zone, both are 2.

`Population_TopUp` 0x82266090. Traced.

1. It takes the largest vehicles wanted and the largest people wanted
   over the viewers.
2. The mode is **sparse** when the first viewer is in a boat or flying
   (state 7 or 8), the counts are under 10 vehicles and 5 people, or the
   height value (0x831341D8) is 10 or more. Otherwise it is dense.
3. **No pursuit:** in the dense mode, with the first viewer's state not
   0 (Inferred: in a vehicle), the vehicles wanted is doubled. **Pursuit active**
   (0x82F0BF08 set): the people wanted is 0.
4. The shortfalls are the wanted counts less those out (vehicles
   0x835F731C, people 0x835F3B08).
5. Vehicles: up to 10 a frame through the ring placer (0x8226ADB0).
6. People: up to 10 a frame through `SpawnTimer_Far` 0x8226A968, 2 at
   most a call, for each viewer not in a boat or flying (states 7 and 8),
   or one that is but under 15 m up: 0x82F0ED34 is the viewer's height
   above the ground, which 0x822644E0 writes from Ground_HeightAt.
7. Any vehicles still short go through `SpawnTimer_Cycle` 0x8226ABE8, 2
   at most.
8. Any people still short go through `SpawnTimer_Near` 0x8226AAD0, 2 at
   most, with the same viewer test.

## Where passers-by come out

Traced, from the two people timers. Only viewers 0 and 1 have rings.

- **Far** (`SpawnTimer_Far`): its clock gains the frame time. Past 0.1 s
  it asks the ring placer (0x8226A438) for people 62 + 8 × random metres
  out along the roads, on the ring structure at 0x8362C000 (the network
  flooded from her road by 0x822644E0, as for vehicles; for a viewer
  afloat or flying, `ViewProbe_Far` 0x82265C58 floods it instead from the
  road nearest a probe 100, 125, 175 or 200 m ahead). The random 0 to 3,
  held to 1, is the most to place (r4): none a quarter of the time. The
  clock then restarts at -0.25 × random s, or -2 × random s when sparse.
- **Near** (`SpawnTimer_Near`): past 0.5 s it asks for one, 8 m along the
  ring structure at 0x8362E430. `ViewProbe_Near` 0x822659F0 builds that
  from the road nearest (within 40 m) a point 50 m out from her along
  her camera's look, turned by an angle argument not read. It restarts at
  -0.25 × random s, or -1 × random s when sparse.
- **The placer** (0x8226A438, flags 0xA, r8 0): for each point where the
  ring meets a road, a counter 0 to 3 turned each point (0x8380ECD0)
  picks the way (bit 2) and the road's first walkway lane (kind 1). A
  group of `rand % 2 + 1` comes out there (0x8226C618), its members 1.5 +
  2 × random metres apart. Each spot must be 35 m or more flat from every
  player and no more than 400, no more than 8 m above the nearest, seen
  by a player with a 5 m ball (0x8226BF00 mode 3), kept by the keep test
  (kind 0), 20 m or more from every player, and its box clear
  (0x8226BD10). Its template comes from the people list of the zone at
  the spot (0x82233A30, 0x82249B90).

## Where they go

`Population_DespawnPass` 0x82263590 runs twice a frame:

- over the first list (0x83453E04), all of it;
- over a rotating window of 20 of the second list (0x83454610).

An object whose transform is gone is dropped from the population list
(up to 32 a pass). Otherwise its kind is:

- 3 when it is in the road registry;
- 1 when it has the vehicle-name component (0x2B8D1FDF);
- 0 otherwise.

`Population_KeepTest` 0x82263318 decides by kind. The distance is flat
(x and z). For a viewer on foot it is to the nearer of the camera and
the point ahead.

| Kind | Always kept within | Always taken beyond | Between |
|---|---|---|---|
| 0 (Inferred: people) | 50 m | 100 m | taken when no player sees a 2 m ball |
| 1 (other vehicles) | 140 m (80 m on foot, dense) | 160 m (150 m on foot, dense) | same |
| 3 (road traffic) | 200 m | 250 m | same |

At most 2 are taken a pass. Traced. The port has kind 3 for its road
traffic (`road_population.rs`).

## What a pursuit sends, and how fast

`Pursuit_ManagerTick` 0x822371F8 runs first in each upkeep. Traced; the
port's `pursuers.rs` already follows it.

1. It notes each viewer's position and velocity.
2. Until the pursuit's resources are in, it only loads them.
3. Then it counts the clock down (0x82238020), lets go of the vehicle
   list, orders every pursuer to hunt (`Pursuers_Tick`), applies the
   leash (`Pursuer_CheckRange`: 200 m, 400 m for boats and helicopters)
   and prunes the unseen waiting ones (100 m).
4. For each spawn type, the shortfall is the table's count (faction ×
   her state × type × level) less those out, or the custom pursuit's
   count. A type is sent only while a pursuit is active and no
   restriction holds it.

| Type | Sender | Her states | Where |
|---|---|---|---|
| Men | `Pursuit_TrySend` 0x822386D8 → `Pursuit_SpawnMan` 0x82239268 | tank, stopped by a road, driving | not read |
| Cars | `Pursuit_SendCars` 0x822387C0 | tank (0.75 behind), stopped (0.5), driving (0.25); else ahead | `Pursuit_SpawnCarBehind` 0x82238918: road point 60 m; `Pursuit_SpawnCarAhead` 0x822396A8: road point 130 m |
| Tanks | `Pursuit_SendTanks` 0x8223A410 | tank, driving | `Pursuit_SpawnTank` 0x8223A0A8: road point 160 m |
| Boats | `Pursuit_SendBoats` 0x82239FC8 | boat, off-road, stopped | `Pursuit_SpawnBoat` 0x82238E88: on water ahead of her (Inferred from a partial read: 1.5 s of her velocity on, 25 to 65 m) |
| Helicopters | `Pursuit_SendHelis` 0x82239DA0 | any | 350 m out (0x8223ADD0), launched at 40 m/s with 8 m/s up |

- **How fast:** each spawner places at most one unit per viewer per
  call, and each type has a gate (0x82F0BF58 to 0x82F0BF64) that the
  spawn (0x82239AD0) sets to 5 s and the clock counts down a whole second
  at a time (per `pursuers.rs`, traced there). So a pursuit adds one unit
  of each kind every 5 s until the table's count is out. Traced.
- **The report.** The scripts start or raise the pursuit: a faction at
  -100 whose witness reports her calls `IncrementPursuit` (a level up, at
  most 3). The first report sets 5 s at the first level, and the next is
  taken 30 s later at the soonest (`reinforce.rs`, from the scripts). The
  level then follows the seconds: under the first level time the lowest
  level, from the second the highest, and the level times default to 200
  and 400 s (the scripts set 120 and 300), at most 700 s (`PursuitClock`,
  [factions.md](factions.md)).

## Port comparison

| What | 360 | Port today |
|---|---|---|
| Vehicles wanted | Zone +0x24; 2 outside; doubled in a vehicle when dense and no pursuit | Same (`road_population::wanted`'s pursuit flag) |
| People wanted | Zone +0x28; 2 outside; 0 during a pursuit | `walker_cap` = zone count (2 outside), 0 during a pursuit |
| Where people come out | 62 to 70 m every 0.1 s, 8 m every 0.5 s | Same rings and placer (`PeopleTimers`, `place_people`), by the zones whose layer is in; in play within 100 m, beyond 50 m only in view ([gaps/no-passers-by-in-cities.md](gaps/no-passers-by-in-cities.md)) |
| Where people go | Kept within 50 m, taken beyond 100 m, unseen between | Same for walkers (`population::person_goes`, two a pass); others by their `HibernationControl` `Distance` (144 m, asleep past 151 m) |
| Soldiers out | Spawners and pursuit, no global cap found | No cap (live spawners as [spawners.md](spawners.md) has them, vehicles' too) |
| Pursuit sends | One a type every 5 s, by her state | Ported (`pursuers.rs`; men not sent: no table asks) |
| Pursuer leash | 200 m, 400 m air and sea | `VANISH` 900 m (invented) |

## Port checklist

1. Passers-by from the timers: keep the zone's people count out (2
   outside zones) by placing them on the far ring (62 to 70 m, every
   0.1 s) and the near ring (8 m, every 0.5 s), at most 10 a frame. Take
   them past 100 m, or past 50 m when no player sees them. Replace the
   fixed walkers and `MAX_WALKERS`. GAPS row 35. Ported: the keep test
   (#1085), the timers, rings and placer (`population::PeopleTimers`,
   `person_spot`; `m2-alpha` `roads.rs` `place_people`), and the
   people's clear-box test (the vehicles' box, 4 × 2 m, 0.2 to 3 m up,
   along the walkway). The placer clears the request's +0x4B at each
   ring point (0x8226A438), so 0x8226BD10 tests the box once there,
   before 0x8226C618 spreads the group; making a person sets +0x4B.
2. During a pursuit, no new passers-by, and no doubling of traffic.
   `road_population::wanted` takes a pursuit flag. GAPS row 36.
3. Pursuers: the 200 m leash (400 m air and sea) and the 100 m unseen
   prune instead of `VANISH`. GAPS row 37.

## Open

- The near probe's angle (`ViewProbe_UpdateNear` 0x822659C4 passes it).
- What 0x82249B90 gives for a spot outside every zone (list 0).
- Which list each despawn pass walks (vehicles, people, or both).
- Where `Pursuit_SpawnMan` places men.
- What the value at 0x82F0ED34 is (Inferred: speed).

## Function index

| Address | Name | Role |
|---|---|---|
| 0x822639A0 | `Population_Upkeep` | Each frame: pursuit, spawners, counts, despawn, top-up |
| 0x82233B88 | `Population_ZoneCounts` | Zone per viewer by priority; vehicles and people wanted |
| 0x82266090 | `Population_TopUp` | Mode, pursuit rule, shortfalls, timers |
| 0x82263590 | `Population_DespawnPass` | A pass over a list; at most 2 taken |
| 0x82263318 | `Population_KeepTest` | Keep and take distances by kind |
| 0x8226A968 | `SpawnTimer_Far` | People 62 to 70 m out, every 0.1 s |
| 0x8226AAD0 | `SpawnTimer_Near` | People 8 m out, every 0.5 s |
| 0x822371F8 | `Pursuit_ManagerTick` | Clock, leash, prune, top-up by type |
| 0x822386D8 | `Pursuit_TrySend` | Men, by her state |
| 0x82239268 | `Pursuit_SpawnMan` | A man (not read) |
| 0x822387C0 | `Pursuit_SendCars` | Cars, behind or ahead by chance |
| 0x82238918 | `Pursuit_SpawnCarBehind` | Road point 60 m |
| 0x822396A8 | `Pursuit_SpawnCarAhead` | Road point 130 m |
| 0x8223A410 | `Pursuit_SendTanks` | Tanks while she is in a tank or driving |
| 0x8223A0A8 | `Pursuit_SpawnTank` | Road point 160 m |
| 0x82239FC8 | `Pursuit_SendBoats` | Boats while she is in a boat, off-road or stopped |
| 0x82238E88 | `Pursuit_SpawnBoat` | Water ahead of her |
| 0x82239DA0 | `Pursuit_SendHelis` | Helicopters 350 m out |
