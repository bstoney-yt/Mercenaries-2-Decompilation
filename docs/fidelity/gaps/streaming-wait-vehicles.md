# The scripts' vehicles came in after the streaming wait, not in it

In the scene trucks-oilcon002 the same code (draft PR 1841) drove trucks 2, 3
and 4 much further on an idle machine than on a busy one: they set off up to
25 s of game time later when it was busy. The original's runs agree at any
load. Worked out from code, scripts and the two reports on 2026-12-28; not
yet run in the game.

Class: Functional bug.

## Cause

A contract is activated *inside* the scripts' streaming wait: the mission
flow module (vz_01a266d2) asks for the state `WaitForStreaming` and hands it
the activation. OilCon002's activation (vz_e11703e1, `LoadVansLayer`) brings
the trucks' layer in there. A teleport does its work inside the same wait
(vz_a8395434). While the wait lasts no game time passes (0x83133EEB). In the
original it lasts until what came in has been read and is awake, so play
starts with the trucks there, however long the reading took.

The port's wait looked only at the props and the world's pieces. The models
of the scripts' vehicles are read on threads of their own, which nobody
counted. The wait ended, play began, and the trucks came in when the clock on
the wall, not the game's, had moved far enough. A frame then took in one
model at most, so twenty waiting models took 0.33 s of game time at 60 frames
a second and 5 s at 4.

| | Original | Port before | Port now | Level |
|---|---|---|---|---|
| What holds `WaitForStreaming` | more than 10 updates counted; the resource manager's four counters at 0, whatever kind of resource; the table of pending wakes (0x836580C4, count 0x836580DC) empty in single player; or 30 s past (update 0x8220F0D0, limit 0x82B7CBA4) | the same 10 and 30 s; props near her and world pieces | also every vehicle's, person's, chunk's and marker's model asked for, and every object waiting to wake | Recovered code; that the port's requests stand for the manager's counters is **inferred** |
| What 0x836580DC counts | the pending wakes: `Hib_QueuePendingWake` 0x8225AD38 inserts in the table it belongs to ([hibernation.md](../hibernation.md)) | not looked at | `ScriptWorld::wake_queue` | Recovered code |
| Models taken in once read | commits and wakes by budgets of time | one a frame | one a tick, and one in a frame without a tick; the same at 60 frames a second | **Invented**, as the one a frame was |
| When a vehicle near her is asked for | as its layer comes in and it is in range | up to 10 ticks later | in the wait and as a layer comes in, at the next tick; else as before | the look itself is **invented** |

Where the port differed from the notes: game-flow.md had the original's rule
for the wait, with the table as an open question. hibernation.md had the
table. Neither said that the port counted no vehicles.

## What supports it, and what is not shown

- In each report the three trucks set off about the same time as each other,
  from the shares of the run they moved: about 13 s late at 13 % load and
  about 28 s late at 69 % (inferred from the reports' shares). That fits one
  shared wait and not a truck's own trouble. Their drivers were aboard in
  both.
- **Not shown:** that these 13 s and 28 s are all this wait. The game cannot
  be run where this was written. The wait still ends at 30 s, as the
  original's does, so a machine that reads for longer than that still sees
  late trucks.
- Ruled out by reading: the wake queue in PR 1841 (objects start awake), the
  boarding of drivers, the detail radius (1000 m), and the scripts' orders
  (none is given to the trucks).

The next run's log says which it was. `streaming wait: over after ...` gives
how long the wait lasted and how much of it props, models and waking objects
each took. `mission vehicle 0x...: in the world at t=..., ... s after it was
asked for` gives each vehicle's delay in the scripts' clock.

## What else waits in this way

Mended with it, as they share the queue: people's models, the delivery
helicopters', chunks', markers' and sleeping vehicles'.

Still by real time or by frame, and left as they are:

- the world's pieces, 24 MB uploaded a frame (`stream.rs`), and the props, 4
  ms of uploads and 10 ms of rebuilding a frame (`props.rs`). Both hold the
  streaming wait, so they matter only in play;
- textures read again finer, 3 ms a frame: looks only;
- the wakes' budget and the budget of the people's minds, in real time as on
  the 360. In play these still depend on the machine;
- the new game's cover and the loading screen's wipe do not count these
  models ([loading-wipe-early.md](loading-wipe-early.md)).

## Tests

`m2-alpha` `mission.rs`:
`no_game_time_passes_until_the_vehicles_are_in_at_any_frame_rate` runs the
wait at 60 and at 4 frames a second;
`models_are_taken_in_after_the_same_game_time_at_any_frame_rate` does it in
play; `vehicles_are_looked_for_at_once_in_the_streaming_wait`. `m2-game`
`mission.rs`: `the_streaming_wait_lasts_until_all_near_her_are_awake`. Each
fails with its part of the change taken out.

## Play check

Take a contract and make a fast travel on an ordinary machine. The world may
stand still a little longer at the start than before, 30 s at most, and the
contract's vehicles should be there when it moves.
