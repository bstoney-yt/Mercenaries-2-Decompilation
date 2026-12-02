# Combat mover states, obstacle detours, the sight queue and the goal list

This page covers the uncited functions of 0x822C0000-0x822CFFFF of the
Xbox 360 program. Most of them belong to systems already described in
[combat-mover.md](combat-mover.md), [ai-planner.md](ai-planner.md) and
[ai-minds.md](ai-minds.md); this page gives them full addresses and
fills in four pieces those pages left out:

- the **state table** of the combat mover, with every state's enter,
  exit and update function;
- how a person on foot **steps around an obstacle** in their way;
- the **sight queue** that spreads line-of-sight checks over frames;
- the **goal list** each mind keeps (four goals at most).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `cmover2-2026-12-02`).

## Summary

- Traced: the combat mover's states live in a table at **0x82B77F1C**,
  five words each (enter, exit, update, id, return id). Read from the
  program:

  | State | Enter | Exit | Update |
  |---|---|---|---|
  | 1 decide | 0x822C4AC8 | 0x822C4B50 | 0x822C4BA8 |
  | 2 fight standing | 0x822C5340 | 0x822C5398 | 0x822C53F8 |
  | 3 to the spot | 0x822C56E0 | 0x822C5790 | 0x822C57D8 |
  | 4 at the spot | 0x822C5880 | 0x822C58D8 | 0x822C5920 |
  | 5 lean out | 0x822C5BE0 | 0x822C5C38 | 0x822C5C80 |
  | 6 fire from the lean | 0x822C5D98 | 0x822C5DF0 | 0x822C5E38 |
  | 7 lean back | 0x822C5F88 | 0x822C5FE0 | 0x822C6028 |
  | 8 dive | 0x822C6138 | 0x822C61B0 | 0x822C6208 |
  | 9 spot lost | 0x822C6698 | 0x822C66E0 | 0x822C6728 |
  | 10 fight crouched | 0x822C67A0 | 0x822C6808 | 0x822C6868 |
  | 11 fight lying | 0x822C6A08 | 0x822C6A58 | 0x822C6AA0 |
  | 17 pop up and duck | 0x822C62E0 | 0x822C6330 | 0x822C6398 |
  | 12 take cover | 0x822C4DC0 | 0x822C4EA0 | 0x822C4EE8 |
  | 13 (unknown) | 0x822C5078 | 0x822C5110 | 0x822C51A8 |
  | 14 throw a grenade | 0x822C7208 | 0x822C72D0 | 0x822C7348 |
  | 15 side-step | 0x822C7708 | none | 0x822C7730 |
  | 16 pass through | 0x822C7CA0 | none | 0x822C7CC0 |

  This matches the short addresses in [combat-mover.md](combat-mover.md).
- Traced: entering state 12 (take cover) posts chatter event
  `a2097691` with a **50 m** range to the chatter manager (see
  [chatter-manager.md](chatter-manager.md)), so a soldier calls out as
  they run for cover.
- Traced: state 1's choice is also driven by a 6-second cycle of the
  game clock: in the first second it may pick crouching (needs 10 m to
  the target), in the first 1.5 s lying (needs 20 m), else standing
  (`CombatMove_S1_Update` 0x822C4BA8).
- Traced: **stepping around an obstacle** (`Mover_AvoidObstacle`
  0x822C2908). The mover first probes **2 m** ahead along its velocity;
  a clear probe means no detour. Otherwise it looks at what is in the way
  and picks the side with the clearer angle, preferring a side whose
  free point is between 4 and 10 m away (squared 16 and 100). With no
  clear side it searches sideways for a gap (`Mover_FindSideGap`
  0x822C30B0) and holds the side-step for **3 s**. A detour target sets
  the mover's goal point (`Mover_SetDetour` 0x822C32E0).
- Traced: the **sight queue** (`SightQueue_Ctor` 0x822CB640,
  `SightQueue_Push` 0x822CB7D0, `SightQueue_Run` 0x822CBEC0): up to
  **255** line-of-sight requests wait in a queue. When it is full, a new
  request replaces the one farthest from the viewer, if the new one is
  nearer. Each frame the queue runs requests of three kinds until 2,000
  are done or the frame's time budget is spent; the rest wait. Up to 8
  callers subscribe for results (`SightQueue_Subscribe` 0x822CC1C0).
- Traced: the **goal list** of a mind (`Goals_InsertAt` 0x822CF6A0,
  `Goals_RemoveAt` 0x822CFFB8): at most **4 goals** of 56 bytes; adding
  one when four are held drops the last. A reset
  (`Goals_Reset` 0x822CF4E8) leaves only the idle goal, kind 0x11 with
  urgency **0.05** (`Goals_InsertIdle` 0x822CF5C8).
  `Goals_PickBest` 0x822CF3D8 takes the one with the highest urgency.
- Traced: a vehicle stopping for boarders keeps a list of up to **16**
  boarding requests (`Mind_AddBoardWhenStopped` 0x822C20C8); each holds
  it for 2 s from now with weight 0.5. A boarder counts as hostile when
  the relation is below **-33** (`Mind_HostileBoarder` 0x822C2560).
- Traced: the fire controller keeps its target for **10 s** once it has
  a line to it (`FireCtl_KeepTarget` 0x822C9118).
- The port: `npc.rs` ports the combat mover's states from
  [combat-mover.md](combat-mover.md). It has no sight queue (checks run
  at once), no 4-goal list and no obstacle detour of this kind.

## The port today

| What | 360 | Rust |
|---|---|---|
| Combat mover states | table at 0x82B77F1C | ported from combat-mover.md |
| Take-cover callout | chatter event, 50 m | check |
| Obstacle detour | 2 m probe, side pick, 3 s side-step | none |
| Sight checks | queued, 255 at most, 2,000 a frame | at once |
| Goal list | 4 at most, idle 0x11 at 0.05 | Rust state machines |

## Port checklist

1. When a person on foot is blocked, probe 2 m ahead and step to the
   clearer side, preferring a free point 4 to 10 m away; hold a
   side-step for 3 s.
2. Play the take-cover callout (chatter event `a2097691`, 50 m) when a
   soldier enters cover.
3. Keep at most 4 goals per mind; reset to the idle goal at urgency
   0.05.

## Measurement

Coverage: 75 functions newly cited (all named, tag `cmover2-2026-12-02`):
7,554 to 7,629 of 38,832 functions (19.45% to 19.65%).

For the port: put a crate between a soldier and his spot and count the
frames before he is past it (360: he turns aside within the 2 m probe).

## Still open

- State 13's purpose.
- The three kinds of sight request (0x822CC908, 0x822CCBD0, 0x822CD0E0).
- What `Mover_FollowRoute` 0x822C1240 drives (it reads resource
  `bcfe6314` and passes a speed of up to 15 over its length).
