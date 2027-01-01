# One vehicle spawners sent a new truck for every one destroyed

Playtest item 40: UP and VZ vehicles blow each other up constantly in the
city. Changed 2026-12-31; not yet played.

Class: Behavioral discrepancy. Priority: P2. See [spawners.md](../spawners.md).

## Where the port differed

| Port before | The 360 | Level | Now |
|---|---|---|---|
| A destroyed vehicle freed its spawner whatever its `SpawnerType`, so another truck came after `SecondsPerCycle` for as long as she stayed | After a spawn, types 2 and 5 always go to state 5, used up (0x82241F10). At later looks the free-standing loop (0x82240FC8) first asks whether the occupant is gone (0x82243320): for these two types the answer is no as long as the spawner holds its vehicle, alive or destroyed; if it holds none, state 5 frees the spawner before the cycle and the spawn are reached. Either way no second vehicle. The seat loop (0x822418A8) tests the same in the same order | Recovered code | As the 360, types 2 and 5 alike |
| - | A stopped spawner starts again from its record, no longer used up: its owner sleeps and wakes (0x822457B8 from 0x82243BB0) | Recovered code | As the 360: `Traffic::wake`, which also stops one whose layer goes |
| Another patrol vehicle after a wreck | Type 0 is not used up by its type (a `ChanceToDeactivate` roll can still do it), so its cycle runs (0x82240780) and it sends another | Recovered code | Unchanged |

The fight itself is original: the city's layers place both sides' trucks.

## Contracts

None was found that needs a replaced truck:

- The contracts' scripts are the original's, and there no second one comes.
- The scripts that switch spawners (`Ai.TweakAttachedSpawners`: GurCon002,
  OilCon002, the destroy-set jobs, `DangerousBuilding` and one shared module)
  were found by searching all listings for the name; those of the two
  contracts name buildings and lists of soldiers. No listing names
  `PointTraffic`, as many vehicle spawners are called.
- The port gives a spawner's vehicle no script guid when it comes in
  (`Loaded::WorldVehicle`), so a script cannot be waiting for the next one.

Not checked: a contract played through with every such truck destroyed.

## Open

- A script turning a spawner's group off and on starts it afresh on the 360
  (0x822453D8, 0x82242DC8). The port waits for its owner to sleep and wake,
  as it does for people's spawners
  ([spawners-starved.md](spawners-starved.md)).
- `ChanceToDeactivate` and the skip roll are not run for vehicle spawners.
  Whether any vehicle spawner's record sets them was not looked up.
- A load (a retry) does not start a used up spawner afresh here. None of the
  steps traced for the 360's reset (0x8230C740, [death.md](../death.md))
  touches the live spawners; one of them (0x821F0558) could not be read.

## Play check

Stand in the city, destroy a VZ and a UP truck and wait half a minute: no
other comes to their places, while UP patrols still pass. Drive more than
430 m away and come back: the trucks stand there again. The log's
`spawner vehicle` lines say `used up` for the two.

Tests: `a_wreck_of_a_spawner_that_sends_once_is_not_replaced`,
`a_used_up_spawner_sends_again_once_it_starts_afresh`,
`a_wreck_is_replaced_once_after_the_cycle`. In the game:
`--used-spawner-check`.
