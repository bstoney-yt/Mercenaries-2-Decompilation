# The scripts' vehicles came in after the streaming wait, not in it

In the scene trucks-oilcon002 the same code (PR 1841, on main since) drove trucks 2, 3
and 4 much further on an idle machine than on a busy one: they set off up to
25 s of game time later when it was busy. The original's runs agree at any
load. Worked out from code, scripts and the two reports on 2026-12-28. The
first version of this change (draft PR 1852) has been measured in the scene
since, [below](#what-supports-it-and-what-is-not-shown); as brought to the
main of 2026-12-29 it has not.

Class: Functional bug.

## Cause

A contract is activated *inside* the scripts' streaming wait: the mission
flow module (vz_01a266d2) asks for the state `WaitForStreaming` and hands it
the activation. **From its checkpoint**, with the note `AllPostsPlaced` set,
OilCon002's activation brings the trucks' layer in there (vz_e11703e1,
`LoadVansLayer` called at line 102). The scene starts that way: the
original by the game's Retry, ours by a script giving the contract the same
note (the comparison's own report). In a playthrough without a retry the
layer comes in otherwise, [below](#when-the-posts-are-delivered-in-play). A
teleport does its work inside the same wait
(vz_a8395434). While the wait lasts no game time passes (0x83133EEB). In the
original it lasts until what came in has been read and is awake, so play
starts with the trucks there, however long the reading took.

The port's wait looked only at the props and the world's pieces. The models
of the scripts' vehicles are read on threads of their own, which nobody
counted. The wait ended, play began, and the trucks came in when the clock on
the wall, not the game's, had moved far enough. A frame then took in one
model at most, so twenty waiting models took 0.33 s of game time at 60 frames
a second and 2 s at 10.

| | Original | Port before | Port now | Level |
|---|---|---|---|---|
| What holds `WaitForStreaming` | more than 10 updates counted; the resource manager's four counters at 0, whatever kind of resource; the table of pending wakes (0x836580C4, count 0x836580DC) empty in single player; or 30 s past (update 0x8220F0D0, limit 0x82B7CBA4) | the same 10 and 30 s; props near her and world pieces | also every vehicle's, person's, chunk's and marker's model asked for, and every object waiting to wake | Recovered code; that the port's requests stand for the manager's counters is **inferred** |
| What 0x836580DC counts | the pending wakes: `Hib_QueuePendingWake` 0x8225AD38 inserts in the table it belongs to ([hibernation.md](../hibernation.md)) | not looked at | `ScriptWorld::wake_queue` | Recovered code |
| Models taken in once read | every finished read is committed, lowest priority value first (`ResMgr_CommitReady` 0x828473E0, [streaming.md](../streaming.md#the-frame-recovered-code)); objects are woken by a budget of time a frame (0x82BD21A4, [hibernation.md](../hibernation.md)) | one a frame | one a tick, at most 6 a frame, and one in a frame without a tick; the same at 60 frames a second | original: Recovered code. Port: **invented**, as the one a frame was |
| When a vehicle near her is asked for | an object in range is queued to wake in the frame the grid finds it (`Hib_UpdateFrame` 0x8225AE18, [hibernation.md](../hibernation.md)); that a layer's newcomers are found in the frame they come in is **inferred** | up to 10 ticks later | in the wait and as a layer comes in, at the next tick; else as before | original: Recovered code but for the part marked. Port: the look is **invented** |

Where the port differed from the notes: game-flow.md had the original's rule
for the wait, with the table as an open question. hibernation.md had the
table. Neither said that the port counted no vehicles.

## When the posts are delivered in play

Without a retry the same `LoadVansLayer` is called in play, once the last post
stands (`AllPostsCheck`, line 1585), and the script asks for no streaming wait
there. Game time runs while the trucks are read, and `StartVansMoving` comes
2 s of game time later whether they are in or not, in the original as in the
port. **This change does not make that independent of the machine:** the
trucks still come in when they have been read. What it does there: they are
asked for at the next tick, and taken in by the tick once read. How late the
original's trucks are there is **Unknown**; the comparison starts from the
checkpoint. Holding play for them would be invented, so it is not done.

## What supports it, and what is not shown

- [traffic-turns-and-lanes.md](traffic-turns-and-lanes.md#the-armoured-trucks)
  found the same late start of some 13 s and left its cause unknown. This
  note gives the cause proposed for it.

- In each report the three trucks set off about the same time as each other,
  from the shares of the run they moved: about 13 s late at 13 % load and
  about 28 s late at 69 % (inferred from the reports' shares). That fits one
  shared wait and not a truck's own trouble. Their drivers were aboard in
  both.
- **Measured on draft PR 1852** (commit 12a34fac, not this one; report
  20261229-080307-test-c-pr1852-again; 5 rides at about 50 frames a second and
  11 to 15 % load, 6 of the original in Xenia). The verdict as a whole is
  **differs**. "Before" is cd1cccb5:

  | | Original | Before | 1852 | Allowed difference | Verdict on 1852 |
  |---|---|---|---|---|---|
  | Truck 2 drives, of 2 minutes | 99.4 % | 91.7 % | 99.0 % | 10 | matches |
  | Truck 3 drives, of 2 minutes | 100 % | 92.0 % | 98.3 % | 10 | matches |
  | Truck 4 drives, of 44 s | 100 % | 78.2 % | 95.5 % | 10 | matches |
  | Way of truck 2 | 906 m | 776 m | 838 m | 60 m | too close to call |
  | Way of truck 3 | 910 m | 768 m | 826 m | 60 m | differs |
  | Way of truck 4 | 337 m | 221 m | 279 m | 25 m | differs |
  | Speed while driving | 27.4 km/h | 24.9 km/h | 25.1 km/h | 2 km/h | too close to call |

  "Matches" means that no difference larger than the normal variation was
  found; "too close to call" is not a match. Not compared: truck 1 (asleep in
  the original), the single marks that jump from truck to truck, what the
  trucks do when someone comes near, the hijacking, pictures and sound. Why
  the way still falls short is **Unknown**.
- **Not shown:** that these 13 s and 28 s were all this wait: the runs' logs
  were not read. The wait still ends at 30 s, as the original's does, so a
  machine that reads for longer than that still sees late trucks.
- Ruled out by reading: the wake queue with PR 1841 (objects start awake), the
  boarding of drivers, the detail radius (1000 m), and the scripts' orders
  (none is given to the trucks).

The next run's log says which it was. `streaming wait: over after ...` gives
how long the wait lasted and how much of it props, models and waking objects
each took. `mission vehicle 0x...: in the world at t=..., ... s after it was
asked for` gives each vehicle's delay in the scripts' clock. Set beside it
main's own `mission vehicle 0x...: its model read N s after it was asked for`,
in real time: that is the reading alone.

## What else waits in this way

Mended with it, as they share the queue: people's models, the delivery
helicopters', chunks', markers' and sleeping vehicles'.

Still by real time or by frame, and left as they are:

- the vehicles and people of **any layer a script brings in during play**,
  outside a streaming wait: they come in once read, as OilCon002's trucks do
  after the last delivery (above);
- below 10 frames a second, models already read, at most 6 a frame from each
  of the two queues (the vehicles loaded at the start, and those asked for
  since). Without the limit a hitch could bring 15 from each, and their
  uploads lengthen the next frame. That is **inferred** from the code: what
  an upload costs was not measured;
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
`models_are_taken_in_after_the_same_game_time_down_to_ten_frames_a_second`
does it in play at 60 and 10; `vehicles_are_looked_for_at_once_in_the_streaming_wait`. `m2-game`
`mission.rs`: `the_streaming_wait_lasts_until_all_near_her_are_awake`. Each
fails with its part of the change taken out. They use made-up requests with the
wait already on. That a layer's vehicles are asked for before the wait can end
is tested only as far as the look at the next tick.

## Play check

Take a contract, retry one from its checkpoint, and make a fast travel, on an
ordinary machine. The world may
stand still a little longer at the start than before, 30 s at most, and the
contract's vehicles should be there when it moves. On a slow machine (10 to 20
frames a second) look also for stutter as many vehicles come in at once: up to
6 models a frame from each queue are uploaded now, where it was one.
