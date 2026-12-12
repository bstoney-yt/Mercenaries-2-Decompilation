# Factions, pursuits, skirmishes and support: the engine's side

This page maps what the 360 program does for factions and the support
menu, around what the port already has:

- where faction standing ("mood") lives (the scripts, not the engine);
- the pursuit: how the scripts raise and lower its level and timer, the
  custom pursuit, and the restrictions;
- faction skirmishes: small fights the engine stages between two hostile
  factions' squads that stand near each other;
- the support menu and strike delivery: what is script code and what the
  engine adds (the plane spawn and the exit point).

The standing rules themselves (attitude bands, bribes, cash and fuel, the
shop, rewards) and the faction-zone trespass detector are in
[economy.md](economy.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `factions-2026-12-02`).

## Summary

- **Standing is script code.** The engine keeps one relation value per
  pair of factions (-100 to 100). Only natives write it: `Ai.SetRelation`
  and `Ai.ChangeRelation` (0x82313578, 0x82313650), and the network copy
  (0x824A0598, 0x824A73E8). No engine code changes or decays it by
  itself. Traced: those four are the only callers of the relation writer
  0x822F0600. So the mood, its decay and its gates on contracts are in the
  scripts (the faction manager), which the port already runs.
- **The pursuit** clock is ported (`api.rs` `PursuitClock`). Missing are
  the level and timer adjustments, the custom pursuit and the
  restrictions. Traced.
- **Skirmishes** are ported (`m2-game` `skirmish.rs`, #966), dormant as
  in shipped play. The engine pairs two squad
  points of hostile factions within 100 m, spawns each squad in a grid
  formation at 5 m spacing, and orders each person to their spot. The
  skirmish ends when everyone in it has died, gone or been taken off.
  Traced.
- **Support** (catalogue, prices, fuel, cooldowns, the menu) is the
  scripts' (`MrxSupportData`, `MrxSupportManager`; `support.rs` reads
  them). The engine supplies the `Airstrike` natives (`airstrike.rs`,
  `strikes.rs`). Newly mapped here: the plane spawn and the exit point.

## Faction standing

There are six factions, indexed in this order (`Faction_InitIndex`,
0x82236010): Allied 0, China 1, Guerilla 2, OC 3, Pirate 4, VZ 5.
`Faction_Index` (0x822360C0) turns a faction template into its index, or
-1. Traced.

The relation between two factions is read by the minds (attitude,
[ai-minds.md](ai-minds.md)), by the skirmish pairing below, and by
`Ai.GetRelation`. It is written only by the natives above. Traced. So
everything that makes a faction like or hate the player more, or drift
back over time, is in the scripts. Inferred: the scripts' faction
manager, which the port's `api.rs` already names as the caller of
`IncrementPursuit`.

## The pursuit

The clock (levels, times, the once-a-second count) is in the port
(`api.rs`, from 0x82236410, 0x82238020, 0x82238398, 0x822384C0,
0x82238570, 0x82238670). The rest:

### Level up and down (`Pg.AdjustPursuitLevel`, 0x82339498)

- **Up** (`Pursuit_LevelUp`, 0x82238320): only when no custom pursuit is
  running and the pursuit is not held (0x82F0B46A clear), and the level
  is under 3. The level goes up by one, capped at the most level
  (`SetMaxPursuitLevel`). The seconds are set to where that level
  starts. Traced.
- **Down** (`Pursuit_LevelDown`, 0x822382A8): a custom pursuit is cleared
  instead. At level 0 the pursuit ends (0x82237F70). Otherwise the level
  drops by one and the seconds are set to where that level starts.
  Traced.

### Adding and taking time (`Pg.AdjustPursuitTimer`, 0x82339668)

Both apply only while a pursuit is active and not held. A negative
amount is passed to the other one. Traced.

- **Add** (`Pursuit_AddSeconds`, 0x822381F8): the seconds go up, capped
  at the most seconds (`SetMaxPursuitTime`). The level then steps up
  (as above) until it matches the level the seconds make.
- **Take** (`Pursuit_RemoveSeconds`, 0x82238168): the seconds go down,
  and the level steps down until it is no higher than the level the
  seconds make.

### The custom pursuit (`Pg.SetCustomPursuit`, 0x8233A858)

Arguments: the faction, the seconds, and a table of what to send. Traced:

- The table is read into four lists of up to 1,024 entries
  (`lua_ParseCustomPursuit` 0x8233A458, 0x8233A320, 0x8233A118). Each
  unit entry has a unit kind (one of five, by the kind names 0x8223A8C0
  knows), a spawn template, and a count.
- `Pursuit_SetCustom` (0x8223A4F8) first clears any custom pursuit. It
  then sums the counts by unit kind and a second index (0 to 5) into a
  6 × 5 table of lists, and fills the lists with the templates.
- If nothing was listed, nothing starts. Otherwise any pursuit is ended,
  the faction is noted, and the pursuit is started at the given seconds
  at the clock's middle level (1 of 0 to 2). With seconds below 0 it runs at 100 s and is held: the
  level and timer adjustments above do nothing to it.
- `Pg.ClearCustomPursuit` (`Pursuit_ClearCustom`, 0x8223A838) ends the
  pursuit if a custom one was running and empties the lists.

The second index (0 to 5) is her state. Each entry of the table is
`{state, units, counts}`: `state` is looked up (0x8223B568) in the map
0x82237790 fills from the pursuit counts table's `Player Is` names
(Heli, Tank, Boat, OffRoad, Stopped, Driving); `units` is a list of
`{kind, template, n}` (0x8233A118, at most 1,024 entries, a template
that doesn't resolve skipped); `counts` a list of `{kind, n}`
(0x8233A320, n below 1 skipped). Traced. While one is under way the send
(0x822371F8) takes each kind's count from the custom counts for her
state, not the ordinary table's level, and the helicopter send
(0x8223A410) its template from the custom list for her state and kind.
From the samples: six mission scripts start one through
`MrxFactionManager.SetCustomPursuit`, always with -1 s.

### Restrictions

`Pg.RestrictPursuitFaction`, `RestrictPursuitType` and
`RestrictAllPursuit` set flags: one per faction (six bytes at
0x82F0BEE0), one per unit kind (five bytes at 0x82F0BEE8), and one for
all (0x8313414D). `Pg.ClearPursuitRestrictions`
(`Pursuit_ClearRestrictions`, 0x82239F58) clears the chosen groups.
Traced: the send (0x822371F8) reads them each tick, all first, then the
pursuing faction's, then each kind's before that kind's send.

## Skirmishes

Two squads of hostile factions that stand near each other are set
fighting. Each squad stands at a **skirmish point**: an object that
names a skirmish template.

### Setting up (scripts)

- **`Pg.SetSkirmishTable{Faction, Type, list}`** (0x8233A9B8,
  `Skirmish_SetFactionTable` 0x8223C640): for one faction and one type
  (0 to 9), a list of character templates: name, weight, name, weight,
  up to 64 pairs. Traced. The weights are stored but nothing reads them:
  the spawn picks from the list uniformly (below).
- **`Pg.AddSkirmishTemplate{name, setup, Faction}`** (0x8233AF50,
  `SkirmishTemplate_Set` 0x8223C200): a formation, up to 64 templates.
  `setup` is up to 8 rows. Each row has a list of up to 8 whole numbers
  and two more numbers. In the list, 0 is an empty place; any other
  value is a type from the faction's table, and its sign is the way the
  person faces (negative: backward). The template keeps the count of
  people per row and in all, the widest row, and a spacing of **5 m**.
  Traced. What the row's two other numbers do is open.
- **`Pg.SetGlobalSkirmishState(on)`** (0x8233B128) turns pairing on or
  off. Turning it on pairs at once. Traced.

### Points

A skirmish point registers when its object is made
(`SkirmishPoint_OnCreate` 0x823FFEC0, `SkirmishPoint_Register`
0x8223C778). It takes a slot from a pool of 128, notes its object, its
template, the template's faction and head count, and its position. It
joins the waiting list (up to 32). Traced.

### Pairing (`Skirmish_PairPoints`, 0x8223CBB8)

This runs only while skirmishes are on, no skirmish is running, and at
least two points are waiting. It looks for the first pair of waiting
points where:

- the factions differ;
- their relation is below 0;
- they are less than **100 m** apart.

Both points then move from the waiting list to the running list (up to
8). Only one pair runs at a time. Traced.

### Running (`Skirmish_Tick` 0x8223CAE8, `Skirmish_Update` 0x8223CE38)

The tick is called each frame from the road population update
(0x822639A0). For each running point (`SkirmishPoint_Update` 0x8223C128):

1. If its object is gone, the point ends.
2. The first time, it spawns its squad (`SkirmishPoint_Spawn`,
   0x8223BE08). For each place in the formation:
   - the place is worked out (`SkirmishTemplate_SlotPlace`, 0x8223C330):
     rows go back from the point by 5 m each, along the point's forward
     axis; places in a row are spread 5 m apart along its side axis,
     centred, with a half-place shift for an even count;
   - the person faces the point's forward axis, or its reverse when the
     value is negative;
   - a character template is drawn from the faction's table for that
     type, uniformly: a random index under the list's count
     (0x821AD4D8), the stored weights ignored. It is spawned there
     (0x82409B38).
3. It orders its people (`SkirmishPoint_OrderPeople`, 0x8223BBC0). Each
   person is checked (`SkirmishPoint_PersonStatus`, 0x8223BA38): gone,
   dead (object flag 0x80 at +0x1A, or health at or below 0), or two
   other tests (a vehicle in the list at 0x83658008, and 0x8229DB28).
   Any of these takes the person off the squad. A person newly spawned
   is given the place and its heading on its mind (+0xC94 to +0xCA0,
   flag +0xC71 bit 0x80), and a `moveto` goal (0x20) with the values 14
   and 0.998.
4. While anyone is still on the squad, the point keeps running.

A point that ends (`SkirmishPoint_End`, 0x8223B980) hands its remaining
people back (0x82269CD0) and frees its slot. When only one point is left
running, it ends too. Pairing then runs again. Traced.

Inferred: 14 and 0.998 are the goal's priority and decay. Open: what the
two extra status tests mean, and whether the shipped scripts call the
skirmish natives at all (not checked in this round).

## Support and strikes

The support menu, prices in cash and fuel, the stock and free items, and
the call-in sequence are script code. The port runs them
(`support.rs`, `shop.rs`). Cooldowns, if any, are in the same scripts;
no engine timer for support was found. Inferred (no engine code reads
the support data).

The engine's `Airstrike` natives are in `airstrike.rs` and `strikes.rs`
(the flyby path 0x82392AE8; read in full in
[support-strikes.md](support-strikes.md)). Two more:

- **`Airstrike.SpawnPlaneNew`** (0x82315528, `Airstrike_SpawnPlane`
  0x82392940): spawns the given vehicle template (or a default one) at
  the start, turned to face the target, marks the object (flag 0x40 at
  +0x1A), places it, and gives it a flight order (mode 4) with the given
  speed and the target point. Traced. The argument order is open.
- **`Airstrike.FindExitPoint`** (0x82315428, `Airstrike_ExitPoint`
  0x82391F48): starting at the target, it steps out along the given way,
  each step twice the distance from the object to the target, until it
  is farther from the object than a radius (10 m, or a value from the
  object's data at +0x34, +0x90). It then tests the object's parts
  (0x82184598). Traced up to that test; the rest does not decompile (bad
  instruction data at 0x82392268) and is open.
- **`Airstrike.RemoveDesignator`** (0x82315800, `Designator_Remove`
  0x82290D18): takes the designator out of the owner's hands. Traced.

## Port today

| What | 360 | Port |
|---|---|---|
| Faction standing, decay, gates | scripts | the game's scripts, run as they are |
| Relation store | natives only | `api.rs` `relations` |
| Pursuit clock | 0x82238020 and the rest | ported (`PursuitClock`) |
| Pursuit level and timer adjust | 0x82238320, 0x822382A8, 0x822381F8, 0x82238168 | ported (`PursuitClock::level_up` and the rest; `AdjustPursuitLevel`, `AdjustPursuitTimer`, `SetMaxPursuitLevel`, `SetMaxPursuitTime`); no game script calls them |
| Custom pursuit | lists by her state and kind, 100 s held when seconds < 0 | ported: the clock's middle level, 100 s locked when seconds < 0; its own counts and shuffled lists by her state and kind (`m2-game` `CustomPursuit`, `m2-alpha` `reinforce::CustomLists`); an unknown template is dropped when sent rather than when read |
| Leash | 200 m, 400 m boats and helicopters, every tick | ported for cars, boats and gunships, pursuit or not (`pursuers.rs`, `gunships.rs`) |
| Restrictions | three flag groups | ported (`PursuitRestrictions`, read by the send); no game script calls them |
| `ClearPursuitLock(false)` | only unlocks (0x82339230) | ported |
| Skirmishes | pairing, grid spawn, `moveto` orders | ported, dormant as in shipped play (`m2-game` `skirmish.rs`, #966) |
| Support menu, prices, fuel | scripts | the game's scripts |
| Strike natives | `Airstrike.*` | ported except `SpawnPlaneNew`, `FindExitPoint`: stubs, no shipped script calls them (checked over every script in `vz.wad`) |

## Port checklist

1. `AdjustPursuitLevel(faction, up)`: level up (not custom, not held,
   under 3, capped at the most level) or down (clear custom; at 0 end);
   seconds to the level's start.
2. `AdjustPursuitTimer(faction, seconds)`: add (cap at the most) or take,
   then step the level to the one the seconds make.
3. Custom pursuit: keep the lists by kind; seconds below 0 mean 100 s,
   held.
4. Restrictions: per-faction, per-kind and all flags, read by the send.
5. Skirmishes: the faction tables (pick uniformly; weights unread),
   templates (5 m grid), the 128-slot
   points, pairing (hostile, under 100 m, one pair at a time), spawn,
   `moveto` orders, the end rules.
6. `SpawnPlaneNew` and `FindExitPoint` as above.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82236010 | `Faction_InitIndex` | The six factions' order |
| 0x822360C0 | `Faction_Index` | Faction template to index |
| 0x82238320 | `Pursuit_LevelUp` | One level up |
| 0x822382A8 | `Pursuit_LevelDown` | One level down, or end |
| 0x822381F8 | `Pursuit_AddSeconds` | Add time, raise the level |
| 0x82238168 | `Pursuit_RemoveSeconds` | Take time, lower the level |
| 0x82239F58 | `Pursuit_ClearRestrictions` | Clear the restriction flags |
| 0x8223A4F8 | `Pursuit_SetCustom` | Start a custom pursuit |
| 0x8223A838 | `Pursuit_ClearCustom` | End it, empty the lists |
| 0x8233A458 | `lua_ParseCustomPursuit` | Read the custom table |
| 0x8233A320 | `lua_ParseCustomPursuitCounts` | Counts by kind |
| 0x8233A118 | `lua_ParseCustomPursuitUnits` | Unit entries |
| 0x8223C640 | `Skirmish_SetFactionTable` | A faction's template lists (weights unread) |
| 0x8223C200 | `SkirmishTemplate_Set` | A formation |
| 0x8223C5D8 | `SkirmishTemplate_Find` | Template by name |
| 0x8233AB98 | `lua_ParseSkirmishSetup` | Read the formation rows |
| 0x823FFEC0 | `SkirmishPoint_OnCreate` | A point's object is made |
| 0x8223C778 | `SkirmishPoint_Register` | Into the waiting list |
| 0x8223C9C8 | `SkirmishPoint_Unregister` | Out of the lists |
| 0x8223CBB8 | `Skirmish_PairPoints` | Hostile pair within 100 m |
| 0x8223CAE8 | `Skirmish_Tick` | Each frame |
| 0x8223CE38 | `Skirmish_Update` | Running points; ends |
| 0x8223C128 | `SkirmishPoint_Update` | Spawn once, then order |
| 0x8223BE08 | `SkirmishPoint_Spawn` | Spawn the squad |
| 0x8223C330 | `SkirmishTemplate_SlotPlace` | A place in the grid |
| 0x8223BBC0 | `SkirmishPoint_OrderPeople` | Status and `moveto` |
| 0x8223BA38 | `SkirmishPoint_PersonStatus` | Gone, dead, other |
| 0x8223B980 | `SkirmishPoint_End` | Hand people back |
| 0x8223CF20 | `Skirmish_RemovePoint` | Out of both lists |
| 0x8223CFF8 | `SkirmishPoint_MapRemove` | Out of the object map |
| 0x82392940 | `Airstrike_SpawnPlane` | `SpawnPlaneNew` |
| 0x82391F48 | `Airstrike_ExitPoint` | `FindExitPoint` |
| 0x82290D18 | `Designator_Remove` | `RemoveDesignator` |

## Still open

- The skirmish template row's two extra numbers; the two extra person
  tests. (No shipped script calls the skirmish natives:
  [lua-natives.md](lua-natives.md).)
- `FindExitPoint` past the part test; `SpawnPlaneNew`'s argument order.
