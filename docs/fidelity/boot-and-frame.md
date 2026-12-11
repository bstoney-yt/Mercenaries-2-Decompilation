# Boot, system wiring and the frame tick

This page covers the uncited functions of 0x82210000-0x82220000 of the
Xbox 360 program. That is the plumbing around the game flow described in
[game-flow.md](game-flow.md):

- how the systems are created and wired at boot;
- what happens when a level begins;
- the frame tick, the millisecond clock and the frame task list;
- a few message queues;
- the game flow manager's destructors and static set-up.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `bootflow-2026-12-02`). Most of this block is engine
plumbing that the port does in its own way. Only the clock rule matters to
behaviour.

## Summary

- Traced: the game keeps a **millisecond clock** (`Clock_Advance`
  0x82217B10). Each frame adds dt x 1,000 as whole milliseconds
  (0x83134650) and carries the fraction to the next frame (0x8380F1C4),
  so no time is lost to rounding. It also counts frames (0x83134640).
- Traced: on first boot `Systems_Wire` 0x82215FD8 creates the systems once
  and stores each in its global. These are the globals the rest of the
  docs name, for example:
  - the road manager 0x83453DF4 into 0x831341CC;
  - the population's AI registry 0x83458D30 into 0x831342A8;
  - the save manager 0x8348F5A8 into 0x83134474;
  - the road graph into 0x82F0EC8C.

  It then resets every registered system (list 0x82B7C738) and clears
  the 200 m object grid.
- Traced: when a level begins (`Level_Begin` 0x82216860), the game does
  these steps in order:
  1. It sets the HUD marker settings (`Hud_InitMarkerSettings`).
  2. It lets each registered system start the level, unless the
     mission-skip flag 0x82B7C953 is set.
  3. It clears the object grid.
  4. It starts the level's sound (`Sound_LevelStart`).
  5. It loads the core resources (`Boot_LoadCoreResources`).
- Traced: `Res_WaitReleased` 0x82212350 waits until a resource is truly
  gone. It pumps the resource manager and the script loader in batches
  of 10, and asks for the release again every 11 batches.
- Traced: `Pad_ReadyMask` 0x82215178 marks which of the four controllers
  may give input. In flow states 0x17 and 0x18 it reads one ready flag of
  each pad's player (+0x235); in other states it reads another (+0x234).
- Traced: queue limits. `MsgQueue83207588_Push` 0x8221F3E8 holds at most
  20 entries (the player slot's layer events, see
  [player-slot.md](player-slot.md)). `MsgQueue83242C20_Push` 0x822135D0
  holds 256 entries of 0x120 bytes. `MsgQueue83238F90_Push` 0x822137C8
  holds 1,024.
- Inferred: `Objects_CountBySector` 0x82218C90 sorts the objects into a
  3 x 3 grid of sectors round the camera, with a 5 m dead zone. It looks
  like a debug statistic.

## The frame (recovered code)

- `Game_Tick` 0x82217358 runs the debug overlay when it is on
  (`Debug_Overlay` 0x8221E090), then the frame update (`Game_FrameUpdate`
  0x8221E340).
- `FrameTasks_Run` 0x82217BD0 and `FrameTasks_Next` 0x82217D18 step a
  list of frame tasks (0x83650F2C), one after another.
  `FrameTasks_Reset` 0x822177A8 empties it.
- `Thread_CreateWorker` 0x822172A0 creates a worker thread object of
  0x330 bytes.
- `Ini_ReadSettings` 0x8221B940 and `Ini_ReadSetting` 0x8221B878 read the
  settings file section 0x097C5BB7 into the registered settings.

## The port today

| What | 360 | Rust |
|---|---|---|
| Game clock | whole milliseconds, fraction carried | seconds as floats |
| System set-up | globals wired once at boot | Rust ownership, no globals |

## Port checklist

1. No item: the port's own set-up replaces this plumbing. A timer that
   must match the 360 to the millisecond should count whole milliseconds
   and carry the fraction, as `Clock_Advance` does.

## Measurement

Coverage: 105 functions newly cited (104 named, tag `bootflow-2026-12-02`,
and game flow state handlers named earlier): 7,021 to 7,126 of 38,832
functions (18.08% to 18.35%).

## Still open

- What the two ready flags (+0x234, +0x235) of a pad's player mean, and
  which states 0x17 and 0x18 are.
- What queues 0x83242C20 and 0x83238F90 carry.
