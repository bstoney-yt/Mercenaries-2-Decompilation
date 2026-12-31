# Spawners: who comes out of buildings, vehicles, turrets and paths

This page maps the 360 program's spawner engine: what a live spawner
is, the four kinds the engine keeps them in, how one is started and
stopped, the per-frame loop that decides when it sends someone, how it
picks what to send from its `UnitList`, and what happens to the one it
sent. The data side (`PopulationSimpleSpawner` records, `PopulationList`
templates) and the scripts' group switches are already read by the port
(`m2-engine` `population.rs`, `m2-game` `spawner_tweak.rs`, `m2-alpha`
`npc.rs`); this page fills in the engine behind them.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `spawners-2026-12-02`).

Why this system: the round was asked for faction standing and contracts,
but both are already mapped ([factions.md](factions.md),
[contracts.md](contracts.md), [economy.md](economy.md)), so the round
took the biggest uncited block of gameplay functions instead. That was
this one: 50 functions from 0x82240078 to 0x822499B0, 46 of them not
cited anywhere before.

## Summary

- Traced: a pool of **256** live spawners (0x94 bytes each), taken by one
  of four lists: **hardpoint** spawners (at most 200), **free-standing**
  (100), **seat** (200) and **path-group** (64). A spawner record's two
  flags and `PathCount` choose the list.
- Traced: spawners start when their owner streams in and stop when it
  streams out (`Spawners_FrameStep` 0x82243BB0, each frame from
  0x822639A0), one per `SpawnerName` per owner, and only if the start test
  passes (`ChanceNotActive` or the scripts' group settings).
- Traced: each live spawner is looked at every **0.1 to 3.1 s** (a new
  random wait each time), not every frame. It then counts down a start
  delay, then its `SecondsPerCycle`, and spawns once per cycle while its
  occupant is gone, the player is within (or beyond) its radius, and its
  owner's damage state allows it.
- Traced: what it spawns comes from its `UnitList` by one of eleven pick
  modes (field 72): uniform, weighted, a per-owner "deck" without
  repeats, or by the owner's health.
- Traced: after a spawn it can switch itself off for good
  (`ChanceToDeactivate`, and always for `SpawnerType` 2 and 5), or skip
  cycles (`SkipPercentChance` with limits on skips and spawns in a row).
- Traced: the field the port reads as a far reach (`d192b18a`, field 56)
  is a **leash**: when the one sent gets further than that from the
  spawner, the spawner lets it go and may send another.
- Traced: every spawn calls the owner's `DangerousBuilding` script
  function `OccupiedBuildingSpawnCallback` and can open a door on the
  owner (field 40), which it shuts again three seconds before the next
  cycle ends.

## A live spawner

`Spawner_InitFromRecord` (0x82242048) copies a `PopulationSimpleSpawner`
record (the data fields at the left, by byte offset in the record) into a
live spawner. Field names are the port's (`population.rs`); names in
brackets are this page's, from what the code does. Traced:

| Record | Live | Meaning |
|---|---|---|
| 32 `SpawnerName` | +0x20 | one spawner of each name per owner |
| 36 [hardpoint or seat name] | +0x28 | hardpoint on the owner it spawns at, or the seat it fills |
| 40 [door] | +0x30 | a door of the owner opened on each spawn (hash 0x2A792A6B or 0: none) |
| 44 `UnitList` | +0x2C | the `PopulationList` it spawns from |
| 48 [squad source] | +0x34 | `SpawnerType` 3: the squad the one sent joins |
| 52 `SecondsPerCycle` | +0x6C | cycle length, s |
| 56 `d192b18a` [leash] | +0x70 | release the one sent beyond this, m (off at 0.0001 or less) |
| 60 `ActiveRadius` | +0x74 | radius for the radius test |
| 64 `PathSpacing` | +0x84 | path group: spacing, m |
| 68 [start template] | +0x3C | spawned once at the spawn place when the start delay ends |
| 72 `87f967e5` [pick mode] | +0x8E | how a template is picked from the list |
| 76 `SpawnerRadiusType` | +0x88 | 0 to 6, see below |
| 80 `a57afeeb` [state] | +0x89 | 0 off, 1 on, 2 to 4 gated by damage, 5 used up (set at run time) |
| 84 `SpawnerType` | +0x8A | 2 and 5 spawn once; 3 feeds a squad; 6 free-standing road vehicle |
| 88 `SpawnerGroup` | +0x8B | group 0 to 7 for the scripts' switches |
| 92 `SkipPercentChance` | +0x78 | chance to skip a cycle, ×0.01 |
| 93 [most skips in a row] | +0x8F | at most 100; 0 is no limit |
| 94 [most spawns in a row] | +0x90 | at most 100; 0 is no limit |
| 95 `ChanceNotActive` | +0x7C | chance not to start, ×0.01 |
| 96 `ChanceToDeactivate` | +0x80 | chance to switch off after a spawn, ×0.01 |
| 97, 98 [start delay] | +0x60 | delay = field 97 + random × field 98, s |
| 99 `PathCount` | +0x8D | over 0: a path group of this many |
| 100 [free-standing] | flag 0x80 | spawns at its own place, not on a hardpoint |
| 104 [rise-in] | flag 0x40 | hardpoint spawner whose occupant rises into place |
| 108 `TrafficSpawner` | flag 0x10 | what it sends joins traffic and is never released by it |

The live record also keeps the owner (+0x24), the one sent (+0x40), a
held seat occupant (+0x50), the hardpoint part's physics body (+0x48),
the seat (+0x4C), the cycle countdown (+0x5C), the re-check wait (+0x64)
and the time gathered since the last look (+0x68), and the counts of
skips and spawns in a row (+0x91, +0x92). Flag 0x04 is "path group",
flag 0x08 "the owner has a patrol path", flag 0x20 "the owner's model kind
has been checked". For a rise-in spawner the spawn place is moved by
(0.35, −0.65, 0.25) when it starts.

`Spawner_PoolInit` (0x82241D60, from 0x82262478) fills the free list with
the 256 records and 64 occupant arrays of eight for path groups.

## The four kinds

`Spawner_GatherRecords` (0x82242BD8) sorts an owner's records (its own,
then its template's, skipping names it already has) into four kinds.
Traced:

| Kind | Chosen by | Starts with | Updated by | At most |
|---|---|---|---|---|
| Free-standing | field 100 = 1 | `SpawnerB_Start` 0x82244E58 | `SpawnerB_Update` 0x82240FC8 | 100 |
| Rise-in hardpoint | field 104 = 1 | `SpawnerA_Start` 0x82244B18 | `SpawnerA_Update` 0x82240918 | 200 |
| Seat | the rest, `PathCount` 0 | `SpawnerD_Start` 0x82245188 | `SpawnerD_Update` 0x822418A8 | 200 |
| Path group | `PathCount` over 0 | `SpawnerC_Start` 0x82244FF0 | `SpawnerC_Update` 0x822413A0 | 64 |

- Free-standing: spawns at the spawner's own place (`Spawner_SpawnPlace`
  0x82243740); before spawning, a box around the place must be clear
  (0x82153B30; ±2 m, or ±11 m for templates of class 6, Inferred:
  vehicles). With `SpawnerType` 6 it is a road vehicle instead
  (`Spawner_StartRoadVehicle` 0x82244D40, at most 33 at once).
- Rise-in hardpoint: spawns at the hardpoint named by field 36 on the
  owner and keeps that part's physics body. With `SpawnerType` 0 it looks
  for a seat there (`Ride_SpawnFindSeat` 0x822439C0). The one sent slides
  into place from an offset of (0, −0.2, −0.75) over 0.8 s (rate 1.25 a
  second; only while the spawner's +0x54 object is set, see Still open).
  A spawn whose distance by 0x82266E90 is under 160 m (squared 25,600)
  posts
  a notice 0x7962CAF5 with the value 50 (Open: who reads it). If the
  part's health reaches 0, the spawner is removed and its occupant
  deleted.
- Seat: spawns at the hardpoint and puts the one sent into the owner's
  seat named by field 36 (`Vehicle_SeatByName` 0x8223E6F8). It does not
  start while the owner refuses (the owner object's method +0x9C; Inferred:
  a wrecked vehicle). When it stops, a seated occupant is asked to get out
  (`Spawner_EjectHeldRider` 0x822424B0).
- Path group: when it fires it makes `PathCount` people along the owner's
  path at once, from a random point, each `1 / PathCount` of the path on
  (or `PathSpacing` m where that is shorter), wrapping round; then it is
  used up (state 5). Only paths of model kind 2 or 4 work; others free it.

## Starting and stopping

- Each frame (`Spawners_FrameStep`, skipped while 0x82DE698F is set) the
  objects that streamed in or out since last frame are handled: an object
  whose stream kind (`Object_StreamKind` 0x822440F8) is 2 starts its
  free-standing spawners (`Spawner_StartFree` 0x822446B8) and then the
  others (`Spawner_StartAttached` 0x822443A8); kind 0 stops them all
  (`Spawner_StopOwner` 0x822457B8). Traced.
- A record starts only if no live spawner of that owner has its name
  (`Spawner_NotRunning` 0x822448C8) and the start test passes
  (`Spawner_StartTest` 0x82241C38, already in the port as
  `npc::spawner_starts`). Traced.
- The scripts' group switches (`Ai.TweakAttachedSpawners`) stop a group
  (`SpawnerB_StopOwner` 0x822453D8, `Spawner_StopOwnerAttached`
  0x822454D0) or start one (`Spawner_StartGroup` 0x82242DC8); already in
  the port ([spawner_tweak.rs]). Traced.
- When a spawner takes a record, its start delay is checked at once: if
  it is already 0 and the radius test and damage gate pass, the start
  template is spawned now; else the delay is set to 0.01 s. Traced.

## Each look (all four kinds)

A spawner is looked at when its wait runs out (`Spawner_TickDue`
0x82240078): the wait is reset to 0.1 + random × 3.0 s and the time
gathered since the last look is used as the step. Traced. Then, in order:

1. The occupant: if the one sent is still out, nothing more happens
   (`Spawner_OccupantGone` 0x82243320). It counts as gone when it is
   deleted, dead (health 0), or further than the leash (field 56) from
   the spawn place, which also lets it go (0x82269CD0, not for traffic).
   For `SpawnerType` 3 the one sent is handed to its squad with a goal to
   go to the squad source's place (kind 0x20, a random point within 0.5 m,
   14 m) and an anchor of 50 m, then counts as gone. Path groups wait
   until all eight slots are empty.
2. The radius test (`Spawner_InRadius` 0x82243200): type 0 always passes;
   types 1 to 4 pass within `ActiveRadius`, types 5 and 6 pass beyond it,
   each with its own distance measure (0x82266D38 for 1 and 5, 0x822669F8
   for 2 and 6, 0x822668A0 for 3, 0x822666F8 for 4; Open: which is the
   player, the camera or the ground distance).
3. The damage gate (`Spawner_DamageGate` 0x822404D0), with the owner's
   health fraction (`Spawner_OwnerHealthFraction` 0x82243868: the part's
   for hardpoint and seat spawners, else 1): state 2 waits until the
   fraction is 0 or less, state 3 until the owner's runtime health is
   below its maximum, state 4 until the fraction is below 1.
   Free-standing and path-group spawners pass 1, so states 2 and 4 never
   spawn there.
4. `SpawnerType` 3 needs a squad with room (`Spawner_SquadReady`
   0x82240718: of the owner's squads, the one with fewest members below
   its `SquadSource` size, `SquadSource_PickSquad` 0x822405A8).
5. The start delay counts down; when it reaches 0 the start template
   (field 68) is spawned at the spawn place, and rise-in spawners also
   project decal 0x9620FEB7 there (`Spawner_StartEffect` 0x82240118).
6. The cycle counts down (`Spawner_CycleCountdown` 0x82240780). While
   under 3 s remain, the owner's field-40 door is sent its close request
   (the door bus 0x831C1DC0, see `vehicle_door.rs`). The cycle must reach
   0 to go on; it then restarts at `SecondsPerCycle`.
7. The skip roll (`Spawner_SkipRoll` 0x82241F98): skip if the spawns in a
   row have reached field 94, or, while skips in a row are under field 93
   (or it is 0), at random with `SkipPercentChance`. A skip adds to the
   skip count and clears the spawn count, and the other way round.
8. The spawn (`Spawner_SpawnOne` 0x82243CA0): pick a template, spawn it
   at the spawn place; a pick of −1 (a used-up deck) frees the spawner.
9. After a spawn (`Spawner_OnSpawn` 0x82240E80): keep the one sent; open
   the field-40 door; put it in its seat and wake it from hibernation;
   for `SpawnerType` 3 add it to its squad; roll `ChanceToDeactivate` (or
   always for types 2 and 5) to set state 5 (`Spawner_DeactivateRoll`
   0x82241F10); call the owner's `DangerousBuilding` script function
   `OccupiedBuildingSpawnCallback` with the owner; and post message
   0x065BD62D to the one sent with the value 50 (Open: its name).

A spawner in state 0 (off) or 5 (used up) is freed on its next look
(rise-in and seat spawners also when the part's health is 0). Traced.

## Picking from the list (field 72)

Traced (`Spawner_SpawnOne`, `SpawnList_DrawDeck` 0x82249740,
`SpawnList_PickByHealth` 0x822499B0):

| Mode | Pick |
|---|---|
| 0, 11 | one entry at random, all equal |
| 1 | at random by the entries' weights (a weight under 1 counts as 1) |
| 2 | from the owner's deck: each entry has a count; a draw is weighted by what is left and takes one off; when all are 0 the deck is refilled |
| 3 | as 2, but a draw that gives nothing frees the spawner |
| 4 | as 2, with the deck kept per list instead of per owner |
| 5 | at random among the entries whose number is at most the owner's health × 100 |
| 6 | at random among those above it |
| 7, 8 | by health through 0x822493F0 and 0x82249508 (Open) |
| 9, 10 | nothing (no case) |

From samples (`population.rs`): mode 1 is on 1,368 of 1,411 records; 0,
2, 4, 5, 7 and 9 are on the rest. Inferred: the 9s spawn nothing on the
360.

## The port today

- Reads every record and the scripts' group settings; the start test is
  the 360's (`npc::spawner_starts`).
- Reads the record's look fields (`population::Looks`: 56, 68, 72, 76,
  80, 92-98, 100, 104, 108) at the 360's offsets (2026-12-09).
- People's spawners look as the 360's live spawners do
  (`m2_engine::spawner_look`, `npc::People::refill`, 2026-12-09): the
  0.1-3.1 s look wait, the occupant (gone when dead; let go past the
  leash, field 56), radius types 0-6, the damage gate's states, the
  start delay, the cycle, the skip roll and its limits, and the
  deactivate roll (always for `SpawnerType` 2 and 5). The invented
  `REFILL_CLEAR` (20 m) is gone.
- From the data (1,065 people's spawners with a list): `SkipPercentChance`
  0.42 with limits 4/2 and `ChanceToDeactivate` 0.2 on 229 (cycle 25 s);
  state 3 on 210, all destroyers'; radius type 0 on 200, 1 on 844, 3 on
  7, 5 on 14; start delays on 239; no start templates. The code skips
  when `SkipPercentChance` is under the roll (0x82242024), so it is the
  chance to spawn.
- Picks by the record's mode (`spawner_look::pick`, 2026-12-09): 0/11 any alike, 1 by weight with the list sorted least first as 0x82248E60 keeps it (so the least weight gets one draw more, the greatest one fewer), 2-4 decks of each entry's weight (at least 1) per owner or per list, refilled when empty (3 uses the spawner up), 9/10 nothing. A draw is kept while its model loads.
- Hardpoint and seat spawners (neither free-standing nor a path group,
  2026-12-09) send from their owner's hardpoint named by field 36 (a
  shown prop's or placed object's model node; rise-in ones moved by
  (0.35, -0.65, 0.25) turned with it), facing as it does; one whose
  owner's model has no such node never starts. They live by the owner's
  health (`Destruction::health_of`): the damage gate holds state 3 (the
  destroyers' crews) until the owner is hurt, and the spawner is freed
  once it is destroyed. An owner whose health the port can't tell is
  taken as whole (Inferred; the 360's fraction is then 0, which frees
  it). From samples: 140 of the layers' guard tower spawners and 67 of
  the destroyers' crew spawners find their hardpoint; 7 rise-in and 6
  seat records do not.
- Every spawn calls `DangerousBuilding.OccupiedBuildingSpawnCallback(owner)`
  (`Mission::spawner_sent`; the module by hash 0x543977F7, the name at
  0x820D23F4).
- Doors (field 40): no record names one (all 0 in the database and the
  layers), so nothing opens; only a rise-in hardpoint's own helper sets
  0x2A792A6B, which the door step skips.
- `SpawnerType` 3 (2026-12-09): the layers' squads (`population::Squad`:
  an entity's `Squad` size, its own or its template's, and its
  `SquadSource` records naming the objects that feed it; 11 `Squad` and
  26 `SquadSource` records) are read. Such a spawner holds until one of
  its owner's squads has room (fewest members under its size, 0x822405A8),
  and at its next look hands the one it sent to that squad: no longer
  the spawner's, going to the squad's place and anchored within 50 m of
  it (0x82243320), so it sends the next. The port's old anchor at the
  spawner's own place is gone. Inferred: the goal is a point within
  0.5 m of the squad's place; members are those alive it handed over.
- The pool (2026-12-09): a list spawner is live only within the
  its owner's hibernation reach (since 2026-12-15: started within 1.2 x
  the owner's `Distance`, stopped 7 m past it, then started afresh from
  its record, its used-up state forgotten, as `Spawner_StopOwner`
  and a new start do), at most 256 at once and 100 free-standing, 200
  rise-in, 200 seat and 64 path-group (0x82241D60 and the four starts).
- Pick modes 5 to 8 by the owner's health x 100 (0x822499B0, 0x822493F0,
  0x82249508; `spawner_look::by_health`), with the owner's fraction for
  hardpoint and seat spawners and 1 for the rest.
- The layers' own squad members (2026-12-09, `m2-game` `links::squad_unit_links`,
  `Ai.Squad`): a `SquadUnitLink` record is owned by a placed unit and
  its extra word (loader 0x823A1918) names the squad, entered in the
  squad link table 0x8365269C. `AddUnit` (0x82313C30) drops the unit's
  links, enters one naming the squad and sets its mind's +0xC34; a
  mind's start (0x822F9F38) takes its first link the same way. A squad's
  members are the links naming it, for the room test (0x822405A8) and
  `lua_Ai_Squad` (0x82310428) alike, whose actions are told by their
  names' hashes: `AddUnit`, `AddUnits`, `RemoveUnit`, `RemoveSquad`,
  `GetUnits`, `GetActiveUnits` (those with an `Ai` component, table
  0x836535B0; inferred: alive), `GetUnitCount`, `GetActiveUnitCount`.
  The port's `Ai.Squad` used a name guess (`<p>.vzsquad1` = the people
  named `<p>.vz1`), which finds 11 of the data's 57 links (7 squads; none
  of PmcCon001's 35, not OilCon001's officer); the links find all.
  From samples: PmcCon001's 35 are in `vz_state_pmccon001old`, which no
  script names (the live `pmccon001` layers carry none), and the only
  squad a script names is `oc001.obj1.vzsquad1` (OilCon001, `GetUnits`).
  Inferred: units in guid order. Not ported: the squad's most members
  (0x082BB08F, `Max`), its move order (0x7481E995) and 0xF9E6FB73; what
  reads a mind's +0xC34; spawners' hand-overs entering their link in the
  scripts' table (the alpha's `Npc::squad` counts them); the placed
  squads have no `SquadSource`, so no spawner room changes.
- No cap on soldiers (2026-12-15); they wake by their own `Distance`.
- Path groups place `PathCount` people along the path at once, at most
  8, and are then used up (2026-12-25; until then the port made one).
  Not done: `PathSpacing`, and a vehicle path group's `PathCount`.
- Only spawners whose layer is in are live, nearest first where the pool
  is short (the order is the port's own), and one that sent someone whose
  model still loads has its one (2026-12-25,
  [gaps/spawners-starved.md](gaps/spawners-starved.md)). The start test's
  chance is rolled anew at each start.
- Vehicle spawners share the pool and its caps with the people's, live
  while their owner is awake; field 56 is only their leash (2026-12-25).
  The invented 8 standing and 8 driving vehicles are gone. The log's
  `spawner people` and `spawner vehicle` lines give, for each, how many it
  keeps, asked for and had made, and why none is out.
- Vehicle spawners (`m2-alpha` `traffic.rs`, 2026-12-24) keep one out each.
  One she takes is still its one, as `Spawner_OccupantGone` has it: held
  until past the leash (never for `TrafficSpawner`, nor `SpawnerType` 2 and
  5), then the cycle. A wreck frees its spawner after the cycle, but one of
  `SpawnerType` 2 or 5 is used up with its first vehicle until its owner
  sleeps or its layer goes (2026-12-31,
  [gaps/one-vehicle-spawners.md](gaps/one-vehicle-spawners.md)). Not done:
  the free-spawn box test (0x82153B30), and for vehicles the skip roll and
  `ChanceToDeactivate`.
- Not done: the part's own health
  (+0x48; the owner's whole health stands for it), the rise-in helper
  object (template 0x2A8EFC41) with its seat and 0.8 s slide, putting
  the one sent into the owner's seat and asking them out (they stand at
  the hardpoint), and the start template (field 68; none in the people's data).
## Port checklist

1. `population.rs`: name fields 36, 40, 48, 56 (leash), 68, 72 (pick
   mode), 80 (state), 93, 94, 96, 97, 98, 100 and 104 as above; drop
   `Spawner::reach`'s use of field 56.
2. Keep live spawners in four kinds with the 360's caps (256 in all; 200,
   100, 200, 64) and start or stop them as their owner streams in or out,
   one per `SpawnerName`.
3. Look at each spawner every 0.1 + random × 3.0 s, with the gathered time
   as its step; run the order above (occupant, radius, damage gate, squad,
   start delay, cycle, skip, spawn, after-spawn).
4. Replace `REFILL_CLEAR` with the 360's rule: the next spawn waits for the
   cycle and for the occupant to be gone (dead, deleted, or past the
   leash), with no distance from the player beyond the radius test.
5. Radius types: 0 always, 1 to 4 within, 5 and 6 beyond (one measure
   for all until the four are told apart; invented).
6. Damage states 2 to 4 and `ChanceToDeactivate` (always for `SpawnerType`
   2 and 5); state 5 frees the spawner.
7. Pick modes 0 to 6 from `UnitList`, with per-owner and per-list decks.
8. Rise-in spawners: the (0.35, −0.65, 0.25) start offset and the 0.8 s
   slide from (0, −0.2, −0.75). Seat spawners: put the one sent into the
   named seat, eject it when the spawner stops. **Ported**
   (`spawner_look::seated`, `Npc::seat`): a seat spawner's one is held at
   the hardpoint; a `SpawnerType` 0 rise-in's starts at the slide's
   offset, turned with the hardpoint, and rises into place at 1.25 a
   second. Both are asked out when their spawner stops. Inferred: the
   helper object (template 0x2A8EFC41) isn't made, and its seat is the
   spawn place; one knocked down or killed falls out of the seat.
9. Call the owner's `DangerousBuilding.OccupiedBuildingSpawnCallback(owner)`
   on each spawn, and open/shut the field-40 door through `vehicle_door`.
10. `SpawnerType` 3: join the squad with fewest members under its size,
    with the go-to goal and the 50 m anchor (`ai_anchor` already has the
    radius).

## Measurement

Coverage: 50 functions named, 46 of them cited for the first time
(5,857 to 5,910 of 38,832 functions with the other addresses this page cites, 15.1% to 15.2%).

For the port, a unit test can pin the look order on one free-standing
spawner with `SecondsPerCycle` 10, start delay 0, no skips: with the
occupant killed at t = 0, the next spawn comes at the first look after
t = 10 s (10.1 to 13.1 s), not at "10 s and the player 20 m away".

## Function index

| Address | Name |
|---|---|
| 0x82240078 | `Spawner_TickDue` |
| 0x82240118 | `Spawner_StartEffect` |
| 0x822402A0 | `SpawnerB_Free` |
| 0x82240300 | `SpawnerD_Free` |
| 0x822403C0 | `SpawnerA_Free` |
| 0x82240470 | `SpawnerC_Free` |
| 0x822404D0 | `Spawner_DamageGate` |
| 0x822405A8 | `SquadSource_PickSquad` |
| 0x82240718 | `Spawner_SquadReady` |
| 0x82240780 | `Spawner_CycleCountdown` |
| 0x82240840 | `SpawnerA_HoldQueueStep` |
| 0x82240918 | `SpawnerA_Update` |
| 0x82240E80 | `Spawner_OnSpawn` |
| 0x82240FC8 | `SpawnerB_Update` |
| 0x822413A0 | `SpawnerC_Update` |
| 0x822418A8 | `SpawnerD_Update` |
| 0x82241C38 | `Spawner_StartTest` |
| 0x82241D60 | `Spawner_PoolInit` |
| 0x82241E28 | `Spawner_Reset` |
| 0x82241F10 | `Spawner_DeactivateRoll` |
| 0x82241F98 | `Spawner_SkipRoll` |
| 0x82242048 | `Spawner_InitFromRecord` |
| 0x822424B0 | `Spawner_EjectHeldRider` |
| 0x82242940 | `Spawner_ListForOwner` |
| 0x82242BD8 | `Spawner_GatherRecords` |
| 0x82242DC8 | `Spawner_StartGroup` |
| 0x82243200 | `Spawner_InRadius` |
| 0x82243320 | `Spawner_OccupantGone` |
| 0x82243740 | `Spawner_SpawnPlace` |
| 0x82243868 | `Spawner_OwnerHealthFraction` |
| 0x82243BB0 | `Spawners_FrameStep` |
| 0x82243CA0 | `Spawner_SpawnOne` |
| 0x82244290 | `Spawner_StartRecordAttached` |
| 0x822443A8 | `Spawner_StartAttached` |
| 0x822445B8 | `Spawner_StartRecordFree` |
| 0x822446B8 | `Spawner_StartFree` |
| 0x822448C8 | `Spawner_NotRunning` |
| 0x82244B18 | `SpawnerA_Start` |
| 0x82244D40 | `Spawner_StartRoadVehicle` |
| 0x82244E58 | `SpawnerB_Start` |
| 0x82244FF0 | `SpawnerC_Start` |
| 0x82245188 | `SpawnerD_Start` |
| 0x822453D8 | `SpawnerB_StopOwner` |
| 0x822454D0 | `Spawner_StopOwnerAttached` |
| 0x822457B8 | `Spawner_StopOwner` |
| 0x822459A8 | `Spawner_StopOwnerRoad` |
| 0x82245A50 | `Squad_MapAdd` |
| 0x82245B90 | `Squad_MapRemove` |
| 0x82249740 | `SpawnList_DrawDeck` |
| 0x822499B0 | `SpawnList_PickByHealth` |

## Still open

- Which distance each radius type measures (0x82266D38, 0x822669F8,
  0x822668A0, 0x822666F8).
- Pick modes 7 and 8 (0x822493F0, 0x82249508).
- The names of message 0x065BD62D and notice 0x7962CAF5, and the decal
  0x9620FEB7.
- The held-pair queue at 0x8357AA48 (`SpawnerA_HoldQueueStep`). The
  +0x54 object is the rise-in helper `Ride_SpawnFindSeat` 0x822439C0
  makes (template 0x2A8EFC41 at the hardpoint plus (0, 0.1, 0.25),
  flagged 0x40 at +0x1A); its first seat component (0x12531EB9) is the
  spawner's seat, +0x4C, and its door is 0x2A792A6B (not opened).
- The slide is skipped when 0x82467A38 doesn't answer 1 (`Spawner_OnSpawn`
  sets +0x8C from it). What that call reports is not traced.
- What the owner method +0x9C refuses on (Inferred: a wrecked vehicle).
- The road-vehicle spawner (`SpawnerType` 6) and its road map 0x8357AA90.

[spawner_tweak.rs]: ../../crates/m2-game/src/spawner_tweak.rs
