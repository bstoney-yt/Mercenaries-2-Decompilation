# Pursuit units, state machine instances and the heat grid

This page covers the uncited functions of 0x82230000-0x8223FFFF of the
Xbox 360 program:

- the **pursuit's units** once they are out: how far they may stray
  before they are taken away, how unseen ones are cleared, the order
  that sends them after the player, and where new ones appear;
- the name tables the pursuit reads its counts table with;
- **model state machine instances** (the per-object half of
  [melee-and-state-machine-plumbing.md](melee-and-state-machine-plumbing.md)):
  switches, and the script operations that act on objects;
- the death queue's limit, a faction mask and a small heat grid.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `pursuit2-2026-12-02`). The pursuit clock, its levels
and the counts table are in [factions.md](factions.md); the port's
pursuit send is `crates/m2-alpha/src/reinforce.rs`.

## Summary

- Traced: `Pursuit_Init` 0x82236138 fills three name tables for the
  counts table `e480240b` (confirmed with the project's name hash):
  - `Faction`: the Allies (`8baef8f3`) 0, China 1, `f4de0cd1` 2 (the
    Guerrillas, Inferred), OC 3, `b918399e` 4 (the Pirates, Inferred),
    VZ 5;
  - `Player Is`: Heli and Helicopter 0, Tank 1, Boat 2, OffRoad 3,
    Stopped 4 (and `e2ec63dd` 4), Driving 5;
  - `Spawn Type`: Human 0, Car 1, Tank 2, Boat 3, Heli and Helicopter 4.
  `Pursuit_LoadResources` 0x82237DF8 requests the pursuit's resources
  (list 0x82B7C6F8 and the counts table) and reads the table once all
  are in; `Pursuit_ReleaseResources` 0x82236380 lets them go.
- Traced: **pursuers are kept on a leash** (`Pursuer_CheckRange`
  0x82236588). A pursuer more than **200 m** from the nearest player
  (**400 m** for spawn types 3 and 4, boats and helicopters) is taken
  off the pursuit lists and removed. Within range, a person of spawn
  types 1 and 2 (car, tank) who is not in a vehicle is moved to a
  waiting list instead.
- Traced: waiting pursuers are cleared when **no player can see them**
  (`Pursuer_CanDespawn` 0x82236718, a 5 m sight check) and they are
  more than **100 m** away (`PursuitWaiting_Prune` 0x82236D40), or at
  any distance when a list is full (`PursuitWaiting_PruneAll`
  0x82236E08). Each of the five lists holds 64.
- Traced: every pursuer in range is ordered to **hunt the player**
  each tick (`Pursuers_Tick` 0x82236F80): goal kind 0x15 aimed at the
  pursued player, and its feeling toward them set to **-100** (unless
  flag 0x8313414F holds them back). When the pursuit's vehicle list is
  let go (`PursuitVehicles_Release` 0x82236868), its vehicles go back to
  the traffic (`Vehicle_KeepPopulation`) and its people get the same
  hunt order.
- Traced: **where ground and air units appear**
  (`Pursuit_GroundSpawnPoint` 0x82238CA8, `Pursuit_AirSpawnPoint`
  0x82238D98): **125 m** (ground) or **200 m** (air) from the player
  along a direction that turns with each unit sent. A sweep value goes
  up by 0.1 per unit and back to 0 past π; ground units are placed at
  `0.942 + 1.4 s` radians, air units at `0.628 - 0.4 s`. So a group
  fans out instead of stacking on one spot.
- Traced: **the death queue holds 1,024 events** (`DeathQueue_Push`
  0x82232558); further deaths in the same frame are dropped.
- Traced: `Faction_TemplateMask` 0x8223DEF0 gives each faction's
  template a bit: Allied 0x8, China 0x10, Civ 0x20, Guerilla 0x40,
  OC 0x80, Pirate 0x100, `30e4a26f` 0x200, `c6fba403` 0x400, VZ 0x800.
  `TargetFilter_Set` 0x82233EE0 builds "every faction but this one"
  masks from it (the bits XOR 0x1FF8).
- Traced: a **heat grid** of 32 x 32 byte cells (`HeatGrid_Init`
  0x8223F9F0, `HeatGrid_Add` 0x8223FB98): adding to a cell adds the
  full amount to it and half to its eight neighbours, held to 0..255.
  Open: who uses it.
- The port: `reinforce.rs` sends the pursuit's helicopters from the
  same table. The leash, the clearing of unseen pursuers, the hunt order
  and the placement rules are in draft #1041.

## State machine instances (recovered code)

- `SmInstance_Ctor` 0x82231078 makes an object's instance of a state
  machine: a 256-bit flag set, a bone mask, and one slot per state
  filled at start. `SmInstance_SetSwitch` 0x822317A8 and
  `SmInstance_GetSwitch` 0x82231950 set and read a named switch (a
  straight search under 8 switches, a hash index above).
- `SmResource_BuildSwitchIndex` 0x82232178 runs every script once to
  collect the switches they name, sorts them by hash and, from 8 on,
  builds a hash index 1.7 times their count.
- Script operations on objects (`SmOp_*`): set the bone mask by bone
  name, stop the body, remove or kill objects with a tag, queue tagged
  objects and act on the queue later, and hold a counter that releases
  the machine when it reaches 0.
- `Object_InVolumeXZ` 0x82234250 tests a place against a volume
  resource (`6310807f`) across the ground.

## The port today

| What | 360 | Rust |
|---|---|---|
| Pursuer leash | 200 m, 400 m for boats and helicopters | ported (#1041) |
| Unseen pursuers | cleared beyond 100 m when no player sees them | ported for those she puts out of a pursuit's car or tank ([gap note](gaps/unseen-waiting-pursuers.md)) |
| Hunt order | goal 0x15 at the player, feeling -100 | scripts only |
| Spawn points | 125 m ground, 200 m air, fanned | 350 m for air (`gunships.rs`) |
| Death queue | 1,024 a frame | no limit |

## Port checklist

1. Remove a pursuer once it is more than 200 m from every player
   (400 m for a boat or helicopter).
2. Clear waiting pursuers no player can see once they are over 100 m
   away.
3. Each tick, give every pursuer out the hunt goal at the pursued
   player and set its feeling toward them to -100.
4. Place ground pursuers 125 m out, turning the direction with each one
   sent (`0.942 + 1.4 s`, s up by 0.1 a unit, back to 0 past π).

## Measurement

Coverage: 75 functions newly cited (all named, tag
`pursuit2-2026-12-02`): 7,479 to 7,554 of 38,832 functions (19.26% to
19.45%).

For the port: start a pursuit, drive 300 m away from a pursuer on foot
and count the frames until it is removed (360: the next pursuit tick).

## Still open

- Which names `f4de0cd1`, `b918399e`, `e2ec63dd`, `30e4a26f` and
  `c6fba403` hash.
- What the heat grid is fed by.
- How the air spawn point here relates to the 350 m approach in
  `gunships.rs` (0x82239DA0).
