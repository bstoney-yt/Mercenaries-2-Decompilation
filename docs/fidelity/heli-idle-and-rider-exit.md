# The helicopter idle task and leaving a seat

This page covers the uncited functions of 0x822A0000-0x822AFFFF of the
Xbox 360 program:

- the AI **`HeliIdle`** task: move, circle a point, hover with small
  random inputs;
- **leaving a seat**: the exit search and slide, and dropping to the
  ground or falling after leaving an entrance;
- the minigame player mode's set-up, percept kind tests, a full-brake
  post and table plumbing.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `heliidle-2026-12-02`). The planner's task table (cost
3.0 for `HeliIdle`) is in [ai-planner.md](ai-planner.md); exit slides in
[save-slots.md](save-slots.md); helicopter flying in
[ai-state-tree.md](ai-state-tree.md).

## Summary

- Traced: **`HeliIdle`** (`TaskHeliIdle_Update` 0x822AEDB8). It runs
  only for a pilot (seat kind 3); for anyone else it ends at once (result
  3, Open: done or failed). It
  first gives way to flying on ahead while someone is grappled on or
  hijacks it (`Heli_AvoidBlocked`, not obstacle avoidance:
  [gaps/helicopter-against-a-building.md](gaps/helicopter-against-a-building.md)). Then it
  works through three states, kept in the helicopter record (mind
  +0x960, state at +0):

  | State | Does | Moves on when |
  |---|---|---|
  | 0, move | `HeliIdle_MoveStep` 0x822AE970: flies towards its point (`Heli_FlyTo`), or holds and hovers there when close (`Heli_HoverAt`) | the mind has a target (+0x3B8) and a point (+0x80C): that point is kept and the state becomes 1 |
  | 1, circle | `HeliIdle_CircleStep` 0x822AEB28: flies to the point on a circle round the target, radius from record +0x68, raised by +0x6C, along the line it is on now, and turns to face the centre | it is within **6 m** of the radius: the hover time (+0x90) is set from +0x70 and the state becomes 2 |
  | 2, hover | `HeliIdle_HoverStep` 0x822AEC78: faces the point and holds height | the hover time runs out: back to 0 |

  - While hovering, every **0.5 s** (timer +0x94) it posts two random
    inputs on the helicopter input queue 0x831B7420: 0xE6FA6B1B with a
    value from −0.5 to 0.5, and 0x11C78A3C with a value from −1 to 1.
    Inferred: a small drift so a hovering helicopter is not frozen in
    place. Open: the two input names.
  - `TaskHeliIdle_Start` 0x822AF068 sets bit 0 of record +0xD0 when the
    helicopter is airborne and record +4 is above 0.2.
- Traced: **leaving a seat** (`Rider_BeginExit` 0x822A1A28).
  - The rider is taken out of the seat (0x822A1280), and a player mode
    of kind 1 is stopped.
  - Then the exit search runs (`ExitSearch_GetOrCreate`,
    `Vehicle_FindExitPoint`). With no exit point found, the rider is
    placed at the exit at once (`Rider_PlaceAtExit`). Otherwise an exit
    slide is made and added to table 0x83656D04, which
    `ExitSlide_TickAll` steps
    ([gravity-scale-and-seat-helpers.md](gravity-scale-and-seat-helpers.md)).
- Traced: **after leaving an entrance** (`Rider_LeaveEntrance`
  0x822A25A0, `Rider_SnapToGroundOrFall` 0x822A23F8).
  - The ground is found under the person (0x822ED5D8: a ray from their
    own place down to a height of -1,000 m; with nothing met the ground
    is taken as 0), giving their height above it, d. With the water's
    surface (0x821D28D8) over that ground, it counts as no ground.
  - d of **3 m** or more, or no ground found: the event 0x9E33AD21 is
    posted on the animation bus. Inferred: a fall begins.
  - 0.1 ≤ d < 3, or d below 0: the person is put on the ground.
  - 0 ≤ d < 0.1: the person is left where they are.
- Traced: **no exit under the terrain**, from the exit search's
  instructions (`Vehicle_FindExitPoint` 0x8239F440, past where the
  decompiler stops at 0x8239F7AC).
  - The search starts from the vehicle's box centre, dropped onto the
    ground found within 50 m under it (0x820B7FB8).
  - Each place it finds is tested from 0.6 m over it (0x82B7C0E8). If
    the terrain there (0x82194E20) is over that point by less than 30 m
    (0x820BB1F8), the place goes up onto the terrain.
  - Then a ray 50 m down from there gives the place's height, and a
    place whose way up or down is over 0.5 of its distance (0x82B7C108)
    is refused.
  - Every way out but the crawl and the slide's end checks the rider's
    spot as they leave (0x822A2648 -> 0x8229A8D8), which fails more than
    0.6 m under the terrain, and then takes the search's place. The
    crawl (0x822A1A28) takes the search's place at once.
- Traced: **the crawl out of an overturned vehicle** (kind 1, picked when
  the vehicle's up.y is under 0.5, 0x822A2B60). `Rider_BeginExit`
  0x822A1A28 takes the rider out of the seat, stops the character
  controller and runs the search; nothing found, the rider is placed at
  once (0x822A13D0).
  - `ExitSlide_Make` 0x8239ECB0 keeps the search's start (the box centre
    on the ground), the way and its length.
  - `ExitSlide_Step` 0x8239F010 plays stance `Prone` action
    `CrawlExitVehicle` on its first frame, then moves the rider along at
    2.25 m/s (0x82B7C0FC), facing along the way.
  - `ExitSlide_Finish` 0x8239EDA8 stands them there, the controller on.
    From samples (the human state table): `Stand` leads to `Prone`
    `CrawlExitVehicleGetup`, whose `Complete` leads to `Upright` `Idle`.
  - From samples: the crawl's row in the on-foot table plays at 1.5.
- Traced: `AiAct_FullBrake` 0x822ADDB8 posts brake (0x55B8E0A1) = 1.0
  to the vehicle control queue ([ai-driving.md](ai-driving.md)).
- Traced: `Rider_ParentIsHelicopterOnly` 0x822A6A00: the object a rider
  is attached to (link store 0x83656100) has the tag `Helicopter`
  (0x800DC82E, found by hashing) in table 0x83653C4C and not tag
  0x6027D2E1 (Open).
- The port: no `HeliIdle` task (AI helicopters do not circle or
  drift). A rider leaving a seat is not dropped or made to fall by
  height above ground.

## Helpers (recovered code)

- `PgPlayerModeMinigame_Init` 0x822A3BF0 registers the mode as a
  listener on queue 0x831C2498 under the name `PgPlayerModeMinigame`.
  Two deleting destructors: `PgMinigameBase_DeletingDtor` 0x822A2FC0
  and `PgPlayerModeMinigame_DeletingDtor` 0x822A3028.
- Percept kind tests (`PerceptKind_Is2` 0x822AA170, `PerceptKind_Is4_180`
  0x822AA1B0, `PerceptKind_Is4_300` 0x822AA210, `PerceptKind_Is4_280`
  0x822AE538, `PerceptKind_IsNot2Or4` 0x822AA270): the kind bits 1-4 and
  7-9 of a percept.
- `Mind_AtControls` 0x822AA318: seat kind not 0, 6 or 7 (the planner's
  bit 10, [ai-world-state.md](ai-world-state.md)).
  `Mind_VehicleOrBody` 0x822A7610: the vehicle (+0x39C) if any, else
  the body (+0x27C). `Stimulus_SourceObject` 0x822A75C8: a stimulus's
  second object, else +0x40.
- `Segment_ParentSpeedOverLength` 0x822A42E8 and `Segment_ScaledLength`
  0x822A4438: a segment's length (0x822A4510), and the speed of the
  parent object over it. Open: what the segment is.
- `Queue832347E8_Post` 0x822A4230 adds a 12-byte entry to a 256-entry
  queue. Table add and remove: `CompTable[M-R]_*`,
  `ExitSlideTable_AddReplicated` 0x822A2F08.

## The port today

| What | 360 | Rust |
|---|---|---|
| AI helicopter idling | move, circle within 6 m of a radius, hover with random inputs every 0.5 s | `heli_pilot::HeliPilot::idle` (2026-12-09); a pursuit gunship that has not seen her for 30 s (her record gone, no target, so `HeliIdle` in place of `HeliAttack`) flies to where it last saw her and hovers (`gunships::lost_her`); no circle yet (it has no target then) |
| Leaving an entrance | fall from 3 m up; snap to ground from 0.1 m | her exit (2026-12-09): `seats::leave_entrance`; people put out still stand by the door |
| Exit under the terrain | not clear more than 0.6 m under it; the search's place, lifted onto the terrain | her exits and people's (2026-12-17): `seats::under_terrain`, `seats::lifted`. The search's own drop onto the ground and its steepness test are ported for the crawl only (next row). Not ported: the water test |
| Out of an overturned vehicle (kind 1, Crawl) | slides from under the vehicle's middle to the search's place at 2.25 m/s, crawling, then gets up there | hers (2026-12-17): `game::crawl_way` (the search, with its sweeps, drop and steepness test), `seats::Crawl`, `Boarding::crawl`, `--crawl-exit-check`; people put out stand at the search's place at once. No place found: out as from any exit. Not ported: the clear test again at the slide's end |

## Port checklist

1. Give AI pilots the `HeliIdle` cycle: fly to a point, circle a target
   until within 6 m of the radius, hover for a set time with two small
   random inputs every 0.5 s, then start again.
2. After leaving an entrance, put a person on the ground when 0.1 to
   3 m above it; start a fall from 3 m or more.

## Measurement

Coverage: 30 functions newly cited (32 named, tag `heliidle-2026-12-02`;
`Rider_BeginExit` and `TaskHeliIdle_Start` were already cited):
7,932 to 7,962 of 38,832 functions (20.43% to 20.50%).

For the port: leave an idle AI helicopter in view for 30 s and log its
path (360: circles a point, then hovers with slight drift).

## Still open

- Event 0x9E33AD21. (Closed 2026-12-09: the inputs are the stick's lift
  0xE6FA6B1B and sideways 0x11C78A3C, [flight.md](flight.md); the record
  fields +0x68, +0x6C, +0x70 are the `AiHelicopter` record's
  `SearchRadius`, `SearchHeight` and `SearchTime`, words 3 to 5 copied
  by 0x822BCC08 in schema 0x823EF200's order: 30, 20, 5.)
- Tag 0x6027D2E1.
