# AI planner: how a goal becomes a plan, and how a plan runs

This page follows on from [ai-minds.md](ai-minds.md). There, a mind ranks
its goals. Here, the top goal becomes a chain of tasks that the mind then
runs one step at a time. The page covers:

- the full task table (57 tasks: on foot, car, tank, turret, heli, boat)
  with weights and callbacks;
- how a plan is built: the search, the forced chains, the cost of a step;
- how a plan runs: the four callbacks, the status codes, step advance;
- replanning: the abort test each think, and how a plan ends;
- how the tasks drive the mover and the weapons.

The on-foot planner is already ported in `m2-engine` `ai_plan.rs` (state
bits, the 30 on-foot tasks with their preconditions, effects and weights,
the backward search, `MAX_DEPTH` 12, cost twice the weight). This page
does not repeat that and adds what the port does not have yet.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `planner-2026-12-01`).

## Summary

- **Task table.** 57 task descriptors, 0x120 bytes apiece, from 0x82B78088
  to 0x82B7BFC8. Each has a name, four callbacks (think at +0x18, abort
  test at +0x1C, start at +0x20, end at +0x24), precondition masks, effect
  masks and a weight at +0x11C. Traced.
- **Building.** `Mind_Plan` (0x822D90D8) creates a plan from the mind's
  current state and the top goal's state, then runs `Plan_Iterate` until
  the search ends. The open list is kept sorted by cost, cheapest first.
  A goal may force the first tasks of the chain. Traced.
- **Cost.** A step costs its weight times (multiplier + 1), with the
  multiplier 1.0, so twice its weight, plus the cost of the chain behind
  it. Traced (this matches `ai_plan.rs`).
- **Running.** Each think, `Mind_CheckPlan` (0x822D94D8) first asks every
  remaining step's abort test. Any "yes" ends the plan as a failure, which
  makes the mind replan. Otherwise the current step thinks. Traced.
- **Status codes.** A think returns 2 (still running), 3 (done) or 4
  (failed). Done moves to the next step; done on the last step ends the
  plan as a success; failed ends it as a failure. Traced.
- **Mover and weapons.** Movement tasks set a path target
  (`Mind_SetPathTarget`) and step towards it with `Ai_MoveToStep`. Aim and
  combat tasks point the body and the weapon through the body controller
  at mind+0x27C. Traced.

## The task table

Each descriptor is 0x120 bytes. The table below gives the descriptor
address, the name as the program spells it, the weight, and the four
callbacks (a dash is an empty slot). Traced (read from the descriptors).

Three callbacks are shared stand-ins rather than real work:

- 0x82225D30 (`Ai_TaskStillRunning`) does nothing and reports 2, so a
  task with it as its think runs until something else ends it (an abort,
  a new goal, or a script).
- 0x8225E998 (`Stub_ReturnFirstArg`) does nothing; as a start callback it
  means "nothing to set up".
- 0x828280B0 is an empty function that the linker shares with an
  unrelated script binding; as an abort test or end callback it means
  "never abort" or "nothing to tidy". Inferred (identical code folding).

### Turret and tank

| Descriptor | Task | Weight | Think | Abort | Start | End |
|---|---|---|---|---|---|---|
| 0x82B78088 | TurretAttack | 3.0 | 0x822B7C10 | - | 0x822B7B58 | - |
| 0x82B781A8 | TurretIdle | 0.5 | 0x822B7C60 | - | - | - |
| 0x82B782D0 | TankMove | 6.0 | 0x822B6308 | - | - | - |
| 0x82B783F0 | TankAttack | 3.0 | 0x822B6508 | - | 0x822B63A0 | 0x822B6458 |
| 0x82B78510 | TankIdle | 0.5 | 0x822B76A8 | - | 0x822B77D0 | - |
| 0x82B78630 | TankDriveRoads | 0.1 | 0x822B78D8 | - | 0x822B79C0 | 0x822B79E8 |

### On foot

| Descriptor | Task | Weight | Think | Abort | Start | End |
|---|---|---|---|---|---|---|
| 0x82B78760 | HumanTake | 1.5 | 0x822B1820 | 0x822B1840 | 0x822B18C0 | - |
| 0x82B78880 | HumanTakeWeapon | 1.5 | 0x822B1820 | 0x822B1840 | 0x822B18E0 | - |
| 0x82B789A0 | HumanWalk | 12.0 | 0x822B19A0 | - | - | - |
| 0x82B78AC0 | HumanRun | 8.0 | 0x822B1A40 | - | - | - |
| 0x82B78BE0 | HumanWalkSidewalks | 0.5 | 0x82225D30 | - | 0x822B1B80 | 0x822B1BA8 |
| 0x82B78D00 | HumanIdle | 0.5 | 0x822B1BD0 | - | 0x8225E998 | 0x822B1DE8 |
| 0x82B78E20 | HumanDance | 0.5 | 0x82225D30 | - | 0x822B1E10 | 0x822B1E20 |
| 0x82B78F40 | HumanExercise | 0.5 | 0x82225D30 | - | 0x822B1E80 | 0x822B1E90 |
| 0x82B79060 | HumanConverse | 0.5 | 0x822B1EF0 | - | 0x822B1F10 | 0x822B1F20 |
| 0x82B79180 | HumanStop | 0.5 | 0x822B1AF8 | - | - | - |
| 0x82B792A0 | HumanUse | 3.0 | 0x822B1F50 | 0x822B22E0 | - | - |
| 0x82B793C0 | HumanBoard | 1.0 | 0x822B24A8 | 0x822B2520 | - | - |
| 0x82B794E0 | HumanScan | 0.5 | 0x822B25B0 | - | 0x822B25D0 | - |
| 0x82B79600 | HumanAction | 0.5 | 0x822B26F8 | - | 0x822B2718 | - |
| 0x82B79720 | HumanTurn | 0.5 | 0x822B28B0 | - | 0x822B2848 | - |
| 0x82B79840 | HumanAlign | 0.5 | 0x822B28B0 | - | 0x822B2958 | - |
| 0x82B79960 | ScanFromVehicle | 0.6 | 0x822B2A48 | - | 0x822B29C8 | 0x822B29E0 |
| 0x82B79A80 | HumanStand | 0.5 | 0x822B2BF8 | - | - | - |
| 0x82B79BA0 | HumanExit | 5.0 | 0x822B2CF8 | - | 0x822B2C80 | - |
| 0x82B79CC0 | HumanAim | 0.75 | 0x822B3040 | 0x828280B0 | 0x8225E998 | 0x828280B0 |
| 0x82B79DE0 | HumanCombat | 0.5 | 0x822B34A8 | 0x822B3650 | 0x822B3668 | 0x822B3708 |
| 0x82B79F00 | HumanAvoid | 5.0 | 0x822B3928 | - | - | - |
| 0x82B7A020 | HumanTakeCover | 3.0 | 0x822B3A70 | - | 0x822B3970 | 0x822B3A08 |
| 0x82B7A140 | HumanSateRest | 4.0 | 0x822B3C68 | - | - | - |
| 0x82B7A260 | HumanFlee | 4.0 | 0x822B3DE8 | - | 0x822B3CB0 | 0x822B3D38 |
| 0x82B7A380 | HumanObserve | 1.0 | 0x822B4050 | - | - | - |
| 0x82B7A4A0 | HumanSeat | 0.5 | 0x822B4110 | - | - | - |
| 0x82B7A5C0 | HumanRadioIn | 1.0 | 0x822B4220 | - | 0x822B43F0 | 0x822B4490 |
| 0x82B7A6E0 | MindPathMove | 1.0 | 0x822B4538 | - | 0x822B4908 | 0x822B49A0 |
| 0x82B7A800 | MindIdle | 4.0 | 0x82225D30 | - | - | - |
| 0x82B7A920 | HumanInvestigate | 1.5 | 0x822B49C8 | - | 0x822B4C88 | 0x822A2F80 |
| 0x82B7AA40 | humanTriggerAlarm | 1.5 | 0x822B4D70 | 0x822B5230 | 0x822B5050 | - |
| 0x82B7AB60 | RiderExit | 1.0 | 0x822B5330 | - | 0x822B5368 | - |

`ai_plan.rs` has 30 of these 33. Not yet in the port: `ScanFromVehicle`,
`humanTriggerAlarm` (the alarm is driven from `alarm_goal.rs` instead) and
`RiderExit`.

### Helicopter

| Descriptor | Task | Weight | Think | Abort | Start | End |
|---|---|---|---|---|---|---|
| 0x82B7AC88 | HeliMove | 3.0 | 0x822AEF08 | - | - | - |
| 0x82B7ADA8 | HeliIdle | 3.0 | 0x822AF0E0 | - | 0x822AF068 | - |
| 0x82B7AEC8 | HeliTakeoff | 1.0 | 0x822AF2F8 | - | - | - |
| 0x82B7AFE8 | HeliLand | 30.0 | 0x822AF3D8 | - | - | 0x828280B0 |
| 0x82B7B108 | HeliDeliver | 30.0 | 0x822AFA18 | - | - | 0x828280B0 |
| 0x82B7B228 | HeliPickup | 30.0 | 0x822AFF88 | - | 0x8225E998 | 0x828280B0 |
| 0x82B7B348 | HeliAttack | 1.0 | 0x822B1250 | - | 0x822B15B8 | 0x822B1648 |

The weight 30 on landing, delivery and pickup makes the planner use them
only when the goal cannot be met any other way. Inferred (from the cost
rule; no goal was traced that offers a cheaper route).

### Car and boat

| Descriptor | Task | Weight | Think | Abort | Start | End |
|---|---|---|---|---|---|---|
| 0x82B7B470 | CarStop | 0.5 | 0x822AA568 | - | - | - |
| 0x82B7B5A0 | CarDriveRoads | 0.1 | 0x822ABD60 | - | 0x822ABF60 | 0x822ABFC0 |
| 0x82B7B6C0 | CarMove | 1.0 | 0x822AC580 | - | 0x8225E998 | 0x828280B0 |
| 0x82B7B7E0 | CarPassengerIdle | 0.5 | 0x822AC618 | - | - | 0x822AC7C8 |
| 0x82B7B900 | CarIdle | 0.5 | 0x822AC7F0 | - | 0x822AC818 | - |
| 0x82B7BA20 | CarAttack | 3.0 | 0x822ACB28 | - | 0x822AC958 | 0x822ACA50 |
| 0x82B7BB40 | CarPursue | 2.0 | 0x822ADE08 | - | 0x822AC958 | 0x822ACA50 |
| 0x82B7BC68 | BoatStop | 1.0 | 0x822A7730 | - | - | - |
| 0x82B7BD88 | BoatMove | 1.0 | 0x822A8188 | - | - | - |
| 0x82B7BEA8 | BoatAttack | 3.0 | 0x822A9750 | - | 0x822A94E8 | 0x822A9698 |
| 0x82B7BFC8 | BoatIdle | 0.5 | 0x822AA0C8 | - | 0x822AA058 | - |

`CarAttack` and `CarPursue` share their start and end: both set up and
tear down the same driving-at-a-target state; only the think differs.
Traced. Their state bits are in the next section.

## State bits of the vehicle tasks

Each descriptor holds up to 16 preconditions from +0x5C and up to 16
effects from +0xDC. An entry is 8 bytes: the bit number as a 32-bit word,
then the wanted value in the top byte of the next word. A bit number of 0
ends the list. Traced: decoding the on-foot descriptors this way gives
exactly the lists already in `ai_plan.rs`.

| Task | Preconditions | Effects |
|---|---|---|
| TurretAttack | 11, 44 | 35 |
| TurretIdle | 11 | 54 |
| TankMove | 8, 10 | 25, not 21, not 22, 23, not 24 |
| TankAttack | 8, 10, 44 | 35 |
| TankIdle | 8, 10 | 54 |
| TankDriveRoads | 8, 10 | 53 |
| ScanFromVehicle | 11 | 30 |
| humanTriggerAlarm | 5, 1 | 29 |
| RiderExit | 12 | 5 |
| HeliMove | 6, 7, 10, 4 | 25, not 21, not 22, 23, not 24 |
| HeliIdle | 6, 7, 10 | 54 |
| HeliTakeoff | 7, 10, not 4 | 4 |
| HeliLand | 7, 10, 4 | not 4, 21, not 22, not 23, not 24, 25 |
| HeliDeliver | not 5, 6, 7, not 8, not 9, 10, 4 | 25, 41 |
| HeliPickup | not 5, 6, 7, not 8, not 9, 10, 4 | 25, 38 |
| HeliAttack | not 5, 6, 7, not 8, not 9, 10, 4, 44, 13 | 35 |
| CarStop | not 5, 6, not 7, not 8, not 9, 10 | 21, not 22, not 23, not 24 |
| CarDriveRoads | not 5, 6, not 7, not 8, not 9, 10 | 53 |
| CarMove | not 5, 6, not 7, not 8, not 9, 10 | 25, 21, not 22, not 23, not 24 |
| CarPassengerIdle | not 5, 6, 12 | 54 |
| CarIdle | not 5, 6, not 7, not 8, not 9, 10 | 54 |
| CarAttack | not 5, 6, not 7, not 8, not 9, 10, 44 | 35 |
| CarPursue | not 5, 6, not 7, not 8, not 9, 10, 44, 58 | 35 |
| BoatStop | 6, 9, 10 | 21, not 22, not 23, not 24 |
| BoatMove | 6, 9, 10 | 25 |
| BoatAttack | not 5, 6, not 7, not 8, 9, 10, 44 | 35 |
| BoatIdle | not 5, 6, not 7, not 8, 9, 10 | 54 |

A plain number means the bit must be (or becomes) true; "not" means
false. The order is the program's. Traced.

What the new bits mean, judged by which tasks use them (all Inferred; the
on-foot names are those in `ai_plan.rs`):

| Bit | Meaning | Why |
|---|---|---|
| 4 | Airborne | `HeliTakeoff` sets it, `HeliLand` clears it, `HumanExit` needs it false |
| 6 | Seated in a vehicle | `HumanBoard` sets it, `HumanExit` clears it, every vehicle task but the turret and tank ones needs it |
| 7 | The vehicle is a helicopter | heli tasks need it true, car tasks false |
| 8 | The vehicle is a tank | tank tasks need it true, car and heli tasks false |
| 9 | The vehicle is a boat | boat tasks need it true, car tasks false |
| 10 | At the vehicle's controls | `HumanBoard` sets it; driving tasks need it, `CarPassengerIdle` does not |
| 11 | On a mounted gun | turret tasks and `ScanFromVehicle` need it |
| 12 | Riding as a passenger | `CarPassengerIdle` and `RiderExit` need it |
| 29 | Alarm raised | `humanTriggerAlarm` sets it |
| 38 | Picked up | `HeliPickup` sets it |
| 41 | Delivered | `HeliDeliver` sets it |
| 44 | Has a target | every attack task needs it |
| 58 | Target is getting away | only `CarPursue` needs it, on top of `CarAttack`'s list |

Bits 7, 8 and 9 all false means a car. Inferred.

Two consequences for the port:

- A car driver's "attack" goal (35) can be met by `CarAttack` (cost 6) or,
  when bit 58 holds, `CarPursue` (cost 4). The planner picks the pursuit
  whenever it is allowed. Traced (from the weights).
- `TankMove` (cost 12) and `HeliMove` (cost 6) give the same move effects
  as `HumanRun`, so a mounted person reaches a destination without
  getting out. Traced (from the lists).

## How a plan is built

`Mind_Plan` (0x822D90D8) runs when the mind has a top goal and no plan, or
when the previous plan ended. Traced.

1. `Plan_Create` (0x822EA340) makes the plan record. It turns the mind's
   current state and the goal's state into two search nodes
   (`Plan_MakeNode`, 0x822EB1C0) and keeps a reference on each.
2. **Forced chain.** If the goal carries a list of task name hashes, the
   plan looks each hash up in the task registry (0x8363E328, 0x90 bytes
   per entry, the hash at +0x88, the count at 0x83647584). It then builds
   those steps first, last to first, so the plan must start with them.
   Unknown hashes are skipped. Traced. Built back from the goal node, the
   forced tasks are the **last** steps of the plan: the search starts from
   the first forced task's node, whose state is that task's preconditions
   (registry +0x28/+0x30, filled by `TaskRegistry_Add` 0x822E9C80 from the
   descriptor's +0x5C list), so it plans from the current state up to that
   task. Traced. Two goals carry a list (`Goals_Select` 0x822DC468):
   `report` (0x25), on foot, forces `[HumanRadioIn]` (the list at
   0x82DE8B24, hash 0xA8985FF0); `pathmove` (7) passes the list at its
   goal's +0x1C, which its poster supplies. Traced; the
   scripts' `PathMove` goal posts it (0x8230EB48). Ported as `ai_plan::plan_forced`.
3. Each step's cost is the task's weight times (its multiplier + 1) plus
   the cost of the step it leads to. The multiplier is 1.0, so a step adds
   twice its weight. Traced.
4. `Plan_Iterate` (0x822EA808) is called until it reports the search is
   over. Each call takes the cheapest node off the open list and expands
   it (`Plan_Expand`, 0x822EA9A8, which tries every task whose effects
   meet an unmet bit). The children go into the open list in cost order,
   ahead of the first node that costs more, so equal costs keep the order
   they were found in. Traced.
5. A node that cannot be expanded is freed (`Plan_FreeNode`, 0x822EAFB8).
   Traced.
6. When the open list is empty, `Plan_SetExec` (0x822EA598) turns the
   chain that reached the goal into the plan's steps. It frees the nodes
   that carry no task, links the rest in order, and makes the first one
   the current step. The plan counts as found only if at least one step
   came out. Traced.
7. On success the plan is installed at mind+0xC30 and the first step's
   start callback runs. Traced. What the mind does when no plan is found
   is in `Mind_Plan` and was read in outline only. Open.

The search is a cheapest-first search over task chains. `ai_plan.rs`
reaches the same cheapest chain with a depth-limited backward search; the
order in which equal-cost chains are found may differ. Inferred (not yet
compared on a case with a tie).

## How a plan runs

The plan record keeps the current step at +0xC. A step points to its task
callbacks at +0x20 and to the next step at +4; a byte at +0x10 marks a
step that has not started yet. Traced.

Each think, `Mind_CheckPlan` (0x822D94D8) does this:

1. **Abort tests.** It walks the current step and every step after it and
   calls each one's abort test. If any says yes, the plan ends as a
   failure. Traced. Abort tests that exist: `HumanTake` and
   `HumanTakeWeapon` (the item is gone), `HumanUse`, `HumanBoard`,
   `HumanCombat`, `humanTriggerAlarm`. Inferred (what each tests is read
   from their bodies in outline only).
2. **Step.** Otherwise it runs `Plan_Step` (0x822EA668):
   - a step that has not started has its start callback run first. Before
     that the mind's move timer (mind+0x720) is reset, and bit 4 of the
     mind's flags (mind+0x18) is set when the next step needs the mind to
     be standing still on arrival (from its precondition masks at +0x58
     and +0x60). Traced; the meaning of bit 4 is Inferred;
   - the think runs and returns 2, 3 or 4;
   - on 3 or 4 the end callback runs, then the mind's per-step state is
     cleared (0x822C0438, 0x822E23B8);
   - on 3, the plan moves to the next step and reports 2 if there is one.
3. **Result.** 3 from the plan means every step is done: the plan ends as
   a success. 4 means it ends as a failure. Traced.

### Ending a plan and replanning

`Mind_EndPlan` (0x822D95F0) takes a flag for how the plan ended. It
passes the result to the mind's request queue (`Requests_PlanEnded`,
0x822D05C8), runs the current step's end callback, and frees the plan
(`Plan_Destroy`, 0x822D8808). The next think finds no plan and calls
`Mind_Plan` again for whatever goal is now on top. Traced.

`Requests_PlanEnded` takes the request that the plan served off the front
of the queue (entries of 0x38 bytes, count at +0x1E4), whichever way the
plan ended. On one of the two results it first hands the request to
0x822CF330. A lone request of kind 0x11 is kept, and a flag (+0x1E6) is
set instead. For a person riding in a vehicle the result goes to a second
list (0x822CF1A0). Traced; which result calls 0x822CF330, and what kind
0x11 is, are Open.

So the program has no separate "replan" path. A plan is thrown away when:

- a step's abort test says yes;
- a step fails (4);
- the goal list puts a different goal on top (handled in the mind update,
  [ai-minds.md](ai-minds.md));
- a script clears the plan.

## How tasks drive the mover

`Mind_SetPathTarget` (0x822BF7A8) is the one entry point that every
moving task uses: walk, run, the path tasks, combat, cover, investigate,
alarm, and car, tank and boat moves. It refuses a target that is not a
valid place, makes the mind's path request record on first use (at
mind+0x368), and hands the target on to the path request (0x822BF5E0).
Traced.

`Ai_MoveToStep` (0x822B1900) is the step that walk, run, idle and
investigate share. It returns 3 when the mind has arrived (0x822BECB0).
Otherwise it asks the body to move along the path at the given speed
(0x822D19C8) and returns 2, or 4 if the body cannot. Traced.

| Task | Speed passed | When it fails |
|---|---|---|
| HumanWalk | 0.4 | no target (mind+0x7F4 is empty) |
| HumanRun | 1.0 | no target |

`HumanStop` is done once the body's speed is under 1.45. Traced.

`Mind_MoverTick` (0x822BE240) runs once per think before the task. It
fades several of the mind's movement values by 0.995 a think, counts down
the mover's timers, and updates the three movers (0x822BEA78, 0x822BF1C0,
0x822BED80). Traced; what each of the three movers handles is Open.

### Taking cover

`HumanTakeCover`:

- **Start** (0x822B3970) resets the cover search, fills in five cover
  scoring callbacks from the table at 0x82B7800C, and starts the search at
  the mind's own position. Traced.
- **Think** (0x822B3A70) asks for cover from the current threat
  (0x822C95D8 and 0x822C8530), paths there, and keeps the body facing the
  threat. Within 0.1 m of the cover point (0x822CB340) the body stops; the
  task is done when the person has settled into a cover pose. Until then
  a timer (mind+0x1C8) counts the time spent moving. Traced.
- The task fails if the mover has been stuck (mode 0xC) for more than
  6 s. Traced.

## How tasks drive the weapons

All aiming goes through the body controller at mind+0x27C:

- `HumanAim` (0x822B3040) aims at the target from eye height (1.5 m above
  the target's base, 0x822D2260) and stays running. Traced.
- `HumanCombat` (0x822B34A8) picks between the ranged soldier step
  (0x822B3130, see [weapons.md](weapons.md)) and the close-range step
  below by range and line of fire. Traced.

### Close range (0x822B2D30, `TaskHumanCombat_Melee`)

Traced, with the meaning of two fields Inferred:

- The task fails at once if there is no target, if the target is not a
  living person, or if the mind's record of the target is older than
  0.5 s (the record's +0x8C is its age, see [ai-minds.md](ai-minds.md)).
- It is done if the target is already down (state bit 0x20).
- The distances below are compared squared: mind+0x2B8 holds the
  target record's distance times itself (`Mind_MoverTick`, 0x822BE2BC).
  So 4 is 2 m, 1 is 1 m and 0.25 is 0.5 m. Traced (2026-12-02); this
  corrects the earlier reading of 4 m and 0.25 m. The port's
  `ai_close.rs` already reads them squared.
- A melee timer (mind+0x728) runs. When it is above 3.5, or the target is
  more than 2 m away, the timer is set to 4.0 and the person closes in at
  full step. Between 1 and 3 the step is `-1 / (d² + 1)` (backing off).
- Within 1 m:
  - with the timer above 2, the person strikes: the body faces the target
    and plays the strike animation (hash 0x14B44807, blend 50), the timer
    resets to 0, and the task keeps running;
  - within 0.5 m the person just stops and the task is done.
- Otherwise the person steps towards the target, clamped to the mind's
  step limit (mind+0x9A8), and keeps facing it.

### Vehicles

`CarAttack` (0x822ACB28) is done if the target is gone or no longer a
valid enemy, and fails if there is no vehicle target or the target is more
than 20 m out of the car's reach. It reads the car's sensed contacts
(0x822ECE70, up to 8) and steers around them, and paths to the target
through `Mind_SetPathTarget`. Traced for the opening checks; the steering
body (4.7 KB) is Open.

## Port checklist

1. Add the vehicle, turret, heli and boat tasks to the task table with the
   weights above.
2. Add their state bits from the vehicle table above (bits 4, 6 to 12,
   29, 38, 41, 44, 58).
3. Add the plan runtime: four callbacks per task, status codes 2/3/4,
   start on first think, end on 3 or 4, advance on 3.
4. Run every remaining step's abort test before each think; any yes ends
   the plan as a failure.
5. On plan end, take the served request off the queue and plan again
   next think.
6. Support forced chains: a goal's list of task hashes ends the plan.
   Done (`plan_forced`, `REPORT_CHAIN`).
7. Movement tasks: one path-target entry point; walk 0.4, run 1.0; arrive
   returns 3, refused move returns 4.
8. `HumanStop` done under 1.45.
9. Cover: arrival within 0.1 squared (0.316 m), 6 s stuck failure.
10. Close combat: the 2 m, 3.5, 1 m, 2.0 and 0.5 m rules above (all
    compared squared).

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x822D90D8 | `Mind_Plan` | Builds a plan for the top goal and starts it |
| 0x822D94D8 | `Mind_CheckPlan` | Each think: abort tests, then one step |
| 0x822D95F0 | `Mind_EndPlan` | Reports the result to the goals, ends the step, frees the plan |
| 0x822D8808 | `Plan_Destroy` | Frees a plan |
| 0x822EA340 | `Plan_Create` | Plan record, start and goal nodes, forced chain |
| 0x822EA808 | `Plan_Iterate` | One step of the cheapest-first search |
| 0x822EA9A8 | `Plan_Expand` | Expands a node with every task that helps |
| 0x822EA598 | `Plan_SetExec` | Turns the finished chain into the plan's steps |
| 0x822D05C8 | `Requests_PlanEnded` | Takes the served request off the queue |
| 0x822EA668 | `Plan_Step` | Start, think, end and advance one step |
| 0x822EB1C0 | `Plan_MakeNode` | A search node from a state |
| 0x822EAFB8 | `Plan_FreeNode` | Frees a node |
| 0x822BF7A8 | `Mind_SetPathTarget` | The moving tasks' path target |
| 0x822B1900 | `Ai_MoveToStep` | Move along the path; 2, 3 or 4 |
| 0x822BE240 | `Mind_MoverTick` | Per-think mover fades and timers |
| 0x822B2D30 | `TaskHumanCombat_Melee` | Close-range combat step |
| 0x82225D30 | `Ai_TaskStillRunning` | Empty think: always 2 |
| 0x8225E998 | `Stub_ReturnFirstArg` | Empty start |

The task callbacks in the tables above are named `Task<Name>_<Think,
Abort, Start, End>` (or `TaskShared_...` where tasks share one).

## Still open

- Answered: `Mind_BuildWorldState` 0x822E97F0 sets the current state,
  vehicle bits included; see [ai-world-state.md](ai-world-state.md).
- Which plan result sends the request to 0x822CF330, and what request
  kind 0x11 is.
- What `Mind_Plan` does when no plan is found.
- Answered: the scripts' `PathMove` goal posts `pathmove` with a task list
  at +0x1C (its reader 0x8230EB48). What the list holds was not read; see
  [helicopter-path-order.md](gaps/helicopter-path-order.md).
- What each abort test checks, in detail.
- The three movers updated by `Mind_MoverTick`.
- The `CarAttack` steering body and the heli, boat and tank thinks.
- Whether the tie order of the cheapest-first search matters in play.
