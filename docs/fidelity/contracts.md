# Contracts: what the engine does while the scripts run a mission

This page maps the 360 program's side of contracts and missions:

- where the contract logic lives (the scripts, not the engine);
- what the engine does when a contract starts, completes or is cancelled;
- how the engine reads the story's progress back out of the scripts
  (mission states), and what uses it: mission-gated chatter;
- the developer's mission skip;
- where objectives, triggers and the objective HUD are covered already.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `contracts-2026-12-01`).

## Summary

- **The scripts run the contract.** Start, objectives, triggers, success
  and failure are all script code (`MrxTaskContract`, `MrxTaskObjective`
  and the other task modules, read from the install). The engine provides
  natives and events and never steps a contract itself. Traced: no engine
  code reads a contract's objectives; the only engine state a contract
  touches is listed below.
- **Contract start and end** (`Pg.ContractActivated`, `ContractCompleted`,
  `ContractCancelled`) only keep the contract's name in the network
  session record, for the lobby and co-op. Traced.
- **Mission states.** Once a second the engine asks the scripts whether
  the story state is locked. While it is not, it reads every mission's
  state from the bootstrap script every 3 seconds into a 64-slot table.
  Traced.
- **What reads them.** The ambient chatter system: each chatter line can
  name up to three missions, and a line plays only while those missions
  are in the right state. Traced.
- **Triggers** are the script event kinds (`ObjectProximity`, `Boundary`,
  `ObjectInSeat` and the rest), in [script-events.md](script-events.md).
  **Objectives on screen** go through the interface scripts, in
  [hud.md](hud.md) and [../missions-plan.md](../missions-plan.md).

## Where the contract logic lives

A contract is a script task. The task modules (`MrxTask`,
`MrxTaskContract`, `MrxTaskMission`, `MrxTaskObjective`,
`MrxTaskObjectiveDeliver`, `MrxTaskObjectiveDestroy`,
`MrxTaskObjectiveVerify`) decide when an objective is met, when the
contract succeeds or fails, and what is unlocked next
(`MrxMissionFlow.UnlockMission`). They wait on script events for their
triggers and call natives for everything else. From samples (the
install's scripts) and the 360 code (no native steps a task).

The port runs these scripts as they are (`m2-game` `mission.rs`), so the
contract flow itself needs no engine port. What the engine adds is below.

## Contract start and end

| Native | Address | What it does |
|---|---|---|
| `Pg.ContractActivated(name)` | 0x82338888 | Copies `name` (up to 63 characters) into the session record at +0xFC31 and zeroes the float at +0x1C0. When this machine hosts a session, it then clears the host's ready flag (`NetSession_SetReady`, 0x8245F070). Returns true; a missing name is a script error. |
| `Pg.ContractCompleted()` | 0x82338938 | Empties the name and zeroes +0x1C0. Returns true. |
| `Pg.ContractCancelled()` | 0x82338998 | The same as completed. Returns true. |

Traced. The session record is the object at `*0x83134590`; it is cleared
as a whole by `NetSession_Reset` (0x82460B10). The only other code that touches
the name is the session code at 0x824615B8. Traced. The lobby's session
entry carries an `sContract` next to the map name and the friendly-fire
switch (0x8236F000), which is likely where the name ends up. Inferred.

So in single player these three calls change nothing the player sees.
The port's notices for them are enough. Inferred (no single-player reader
was found).

What the float at +0x1C0 counts is open.

## Mission states

### The poll (`Missions_PollStates`, 0x82252A20)

The script tick (0x8230A1E8, [script-host.md](script-host.md)) calls this
after the reset and save calls, before the resource pump and the events.
Traced:

1. While the last answer was "unlocked", two timers count the frame time.
   - Under 1 s on the first timer: every 3 s (second timer) it re-reads
     the states and returns.
   - At 1 s it asks again, as below.
2. It calls `MrxState.IsLocked()` (module hash 0x44568127). If the module
   is not loaded yet, the answer counts as unlocked, but nothing is read
   until the next 3 s re-read.
3. When the answer turns from locked to unlocked, it reads the states at
   once.
4. While locked, it does not read them, and it keeps the state table's
   timer (+0xF248) at 0.

### Reading them (`Missions_ReadStates`, 0x82252BB8)

It calls the bootstrap's `GetMissionStates()` (module hash 0x01A266D2,
the same module whose `Autosave` the tick calls). The script returns a
table of { mission name, state name } pairs. For each pair:

- the mission name is looked up in the mission slot table
  (`MissionSlots_Find`, 0x82255950; sorted hashes at +0xF004, slot
  numbers beside them, up to 64);
- names that have no slot are skipped;
- the state name's hash gives the stored state:

| State | Stored |
|---|---|
| hash 0x7B855F9D (its name is not yet known) | 0 |
| `Active` | 1 |
| `Complete` | 2 |
| anything else | 3 |

The state goes into a byte table of 64 slots at +0xF204 of the world
object (`*0x83134178`). Traced. The two names were found by hashing
candidates with the archive name hash. Inferred: state 0 is the
not-yet-unlocked state.

Slots are handed out by the chatter loader (below), in the order missions
are first named, with state 3 until the first read. Traced.

## Mission-gated chatter

The chatter manager (`PgSysChatter`, built by `Chatter_Create`,
0x82252548, at 0x8346A140) plays people's ambient lines.

### The table (`ChatterTable_Read`, 0x821ACED0)

The chatter table is an asset of "data" chunks (`ChatterTable_ReadChunks`,
0x821AD130), in versions 1 to 3. Each chunk is a list of sets; each set
(`ChatterTable_ReadSet`, 0x821ACB00) has:

- six keys, each mapped through its own enum table (pointers at
  0x82EC55A8);
- a list of lines, 12 bytes each in memory:

| Field | Read as |
|---|---|
| line id | a hash |
| weight | a float, stored as a whole number of hundredths |
| a second value | a float (version 3 only, else 100), stored the same way |
| three mission slots | each a mission name hash (0 for none), turned into a slot |
| flags | a byte; bit 0x20 is set when any mission is named |

Traced. Which keys the six enum tables hold, and what the second value
does, are open.

### Choosing a line (`ChatterSet_PickLine`, 0x821AC400)

A line can be chosen only if all of these hold:

- its flag 0x10 is set;
- its id is not in the recent list (the lookup at world+0xBF34 gives 0);
- its weight is not negative;
- its mission gates allow it.

The gates, with the three slots called A, B and C:

- if B names a mission in state 1 (Active), the line is allowed;
- otherwise, if C names a mission in state 2 (Complete), the line is
  barred;
- otherwise, if A names a mission, the line is allowed only once that
  mission's state is 2 or more;
- a line whose only gate is B is allowed only while B is Active.

Lines of weight 0 are a separate pool. With some in the set, a roll of
under 5 in 1,000 picks one of them evenly. Otherwise the pick is weighted
by the weights of the allowed lines, up to 128 of them. Traced. The
meaning given to A ("after"), B ("during") and C ("until") is Inferred
from the tests.

### Playing it (`Chatter_TryPlay`, 0x82253B70)

Given a list of sets, it starts at a random one and tries each in turn
until one gives a line. It then either:

- marks the line as played, with a recency of 1.5, and posts it to the
  sound queue as a one-off;
- or marks it with a recency of 1.0, puts the speaker on the talking list
  with a 15 s hold, optionally raises a stimulus for it, and plays it on
  the voice system (0x82277B38, channel 5).

Traced; which callers take which branch is open.

## The developer's mission skip

`Sys.SetSkipMission(name)` (0x82345000) copies the name to 0x83133F98
and sets the flag 0x82B7C953 when the name is empty.
`Sys.GetSkipMission()` (0x82344FD0) returns the stored name. Traced. The
port already matches this (`m2-game` `api.rs`).

## Port today

| What | 360 | Port |
|---|---|---|
| Contract flow | scripts | the game's scripts, run as they are |
| `Pg.Contract*` | session name only | notices only (correct for single player) |
| Mission-state poll | 1 s lock check, 3 s re-read, 64 slots | missing |
| Mission-gated chatter | A/B/C gates, weights, 0.5 % zero-weight pool | tables read (`m2_assets::chatter`), lines chosen by event and keys with weights and the zero-weight pool (`m2_engine::chatter_lines`); gated lines are passed over (no mission states yet) |
| Mission skip | name at 0x83133F98 | ported |

## Port checklist

1. Each frame, after the script resets and saves: if unlocked, add the
   frame time to two timers; under 1 s, re-read the states every 3 s.
   At 1 s, ask `MrxState.IsLocked()` again. Read at once when it turns
   unlocked.
2. Read the states with the bootstrap's `GetMissionStates()`: Active is 1,
   Complete is 2, the other known name is 0, anything else 3. Keep 64
   slots.
3. Give missions slots in the order the chatter table names them, with
   state 3 to start.
4. Load the chatter table (sets, lines, weights in hundredths, three
   mission slots, flags).
5. Choose lines with the gates above, the recent list, the 128-line cap
   and the 5-in-1,000 pool for weight 0.
6. Keep `Pg.Contract*` as notices in single player.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82252A20 | `Missions_PollStates` | Lock check and timed re-read |
| 0x82252BB8 | `Missions_ReadStates` | `GetMissionStates` into the 64 slots |
| 0x82255950 | `MissionSlots_Find` | Mission name to slot |
| 0x82252548 | `Chatter_Create` | The chatter manager |
| 0x821AD130 | `ChatterTable_ReadChunks` | The table's data chunks |
| 0x821ACED0 | `ChatterTable_Read` | One chunk: its sets |
| 0x821ACB00 | `ChatterTable_ReadSet` | One set: keys and lines |
| 0x821AC400 | `ChatterSet_PickLine` | Gated, weighted choice |
| 0x82253B70 | `Chatter_TryPlay` | Try sets, play the line |
| 0x82460B10 | `NetSession_Reset` | Clears the session record |
| 0x8245F070 | `NetSession_SetReady` | Ready flags; refreshes players |
| 0x82338888 | `lua_Pg_ContractActivated` | Contract name into the session |
| 0x82338938 | `lua_Pg_ContractCompleted` | Clears it |
| 0x82338998 | `lua_Pg_ContractCancelled` | Clears it |
| 0x82345000 | `lua_Sys_SetSkipMission` | Developer skip |

## Still open

- The name behind state hash 0x7B855F9D.
- What the session's +0x1C0 counts.
- The chatter table's second value. (Its asset type is 0xFA0B8DBC, a
  template's `ChatterSet` names it, and its six keys are the event, three
  object tests, the stance to the target and the speaker's tag: see
  `m2_engine::chatter_lines`.)
- Which chatter callers use which play branch, and what decides when
  people chatter.
