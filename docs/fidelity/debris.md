# Debris: what breaks off, how it flies, and when it goes

This page maps the 360's debris manager (`PgDebrisManager`). It covers:

- which events throw debris, and which `DebrisEffect` records they run;
- where pieces start, when they start, and how they are launched;
- the spawn queue;
- the five disposal pools, the hidden list and the fades.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `debris-2026-12-02`).

Why this block: 0x82208000-0x8220BA00 had 39 uncited functions. It turned
out to be the debris manager, not the game-state helpers the range table
guessed. The pools' weighing is already in [GAPS.md](GAPS.md) (P7); the
`DebrisEffect` component is in [components.md](components.md).

## Summary

- Traced: four sources throw debris: **impacts** (queue 0x83175048),
  **object events** (queue 0x83232DB0, event 0x87D3B9A1), **deaths**
  (queue 0x831B21C0) and the timed spawners that impacts start.
- Traced: a `DebrisEffect` record's `Type` (+0x2C) picks its source:
  0 on an impact, 1 on an impact to a part that is already broken, 2 on
  event 0x87D3B9A1, 3 on death.
- Traced: for impact records, `MinChunkTime` / `MaxChunkTime` are **when
  the pieces appear after the hit** (each piece gets its own random time
  in that window), not how long they last. The port reads them as
  lifetimes.
- Traced: pieces are launched with a random speed between `MinChunkVel`
  and `MaxChunkVel` (times the piece's mass, so the speed is the result)
  and a random spin between -pi and pi (times the mass).
- Traced: no piece has a lifetime. Pieces stay until a disposal pool is
  over its cap and they are the least worth keeping, or until a fade
  ends.

## The update (recovered code)

`DebrisMgr_Update` 0x822089B0 runs each frame:

1. It copies two settings bytes (0x82DE698D) and steps the five disposal
   pools (0x822466E0).
2. It steps the spawn queue (`DebrisSpawnQueue_Step` 0x82209C60) and the
   fades (`DebrisFade_Step` 0x8220A0D8).
3. It reads **impacts**. For each one whose damage-table cell is above 0
   (`DamageTable_Lookup` 0x823987D0, with the impact's two key words; see
   [interaction-tables.md](interaction-tables.md)) it:
   - looks up the decal interaction cell (`Interaction_LookupDecal`, by
     the impact's surface word and the round's `DamageKey`,
     `Object_DamageKey` 0x82398FC0) and takes the template its fifth word
     names;
   - reads the object's damage value (component 0x83656558 +4, refined
     by the hit part's when above 0.01), defaulting to 100 (Inferred: its
     health);
   - for each `DebrisEffect` record of that template whose surface word
     (+4) matches the impact's, with `Type` 0, or `Type` 1 when that value
     is 0.01 or less, adds a **timed spawner** (`TimedSpawner_Make`
     0x82209370) at the hit point and normal.
4. It reads **object events**. For event 0x87D3B9A1 it runs every `Type`
   2 record of the object's template: `Min + rand(Max - Min)` pieces
   from the object's box (`Debris_SpawnFromBox` 0x82208208).
5. It reads **deaths**. It runs every `Type` 3 record the same way, then:
   - hides the dead object (`Debris_Hide` 0x8220A270) when it has no
     component 0xFAF6DA61 and its 0x836571D4 component says so (virtual
     +0xE0 returns 1);
   - flags its 0x83657188 component (+0x67) while a global flag
     (0x83134588 +0x1C) is set;
   - while settings byte 0x82DE698F is clear, puts dynamic objects of
     sub-kinds 1 to 4 into the wreck pool (8 slots; Inferred: wrecks).
6. It reads the event bus (0x835A7A10) and drops any object it names from
   the hidden list (Inferred: removed objects).
7. It trims the hidden list (`DebrisHidden_Trim` 0x8220A578).

`DebrisMgr_Shutdown` 0x822088E8 leaves the four queues and clears
everything.

## Where pieces start (recovered code)

**From a box** (`Type` 2 and 3; `Debris_SpawnFromBox`):

- Each piece starts at a random point **on the surface** of the object's
  physics box (`Debris_RandomPointOnBox` 0x82208130). One of the six
  faces is picked at random; the other two axes are random across it.
- If the point is more than 100 degrees from the direction to the viewer
  (the object 0x831345C8's position), its x and z are turned round, so
  pieces start on the side facing the viewer.
- If the point is above the box's middle, its height is turned down, so
  pieces start on the lower half.
- Its launch direction is from the object's centre to the point
  (Inferred: read through a confused stack copy).
- The pieces are spread over five frames: piece i waits i mod 5 frames.
- It stops early when the spawn queue is full.

**From a hit** (`Type` 0 and 1; `TimedSpawner_Update` 0x82209468):

- The record keeps a seed (an LCG, 0x19660D / 0x3C6EF35F), the time since
  the hit, the piece count, the hit point and the hit normal.
- Each frame it replays the seed to give each piece its time in
  [`MinChunkTime`, `MaxChunkTime`], and starts those whose time fell in
  this frame. The record is removed once the time passes the maximum.
- Each piece starts at the hit point (or the record's hardpoint, +0x54)
  moved by a random direction within 140 degrees of the hit normal
  (`Debris_ConeDir` 0x822096E8), which is also its launch direction.
- The pieces of one frame are spread over five frames, as above.

## The spawn queue (recovered code)

`DebrisSpawnQueue_Push` 0x8220A8A8 adds an entry (0x44 bytes) to a queue
of **40**. An entry holds the piece's object (0 until spawned), its delay
in frames, its template, its place, its speed range, its direction and
an effect kind.

`DebrisSpawnQueue_Step` 0x82209C60, for each entry:

1. counts the delay down; at 0,
2. spawns the template at its place (0x82409AA8), puts the piece in a
   pool (`Debris_AssignPool` 0x822099B8) and asks for it to wake;
3. once the piece's state says it is awake, starts it
   (`Debris_Activate` 0x82209B40): it marks it live, starts effect kind
   1, 2 or 3 (`Effect_SpawnByKindIfFree`, see [vfx.md](vfx.md)), sets its
   model's fade to 1, and launches it (`Debris_Launch` 0x82209848);
4. drops the entry when the piece is started or could not be made.

`Debris_Launch` queues two impulses on the deferred impulse queue
(0x8319C8B8): a linear one of `(min + rand x range) x mass` along the
direction, and an angular one of `(rand x 2pi - pi) x mass`.

## The pools (recovered code)

`Debris_AssignPool` puts each new piece in one of five pools, each of
which disposes of the least worth keeping when over its cap
([GAPS.md](GAPS.md) P7 has the weighing):

| Pool | Cap | Per update | Who goes there |
|---|---|---|---|
| 0x8344F7B8 | 40 | 16 | small pieces (radius below 4 m, or 10 m with the settings byte) |
| 0x834505B0 | 64 | 32 | larger pieces |
| 0x834513A8 | 8 | | dead dynamic objects of sub-kinds 1-4 (Inferred: wrecks) |
| 0x834521A0 | 40 | | objects with component 0x4AD655B0 |
| 0x83452F98 | 20 | | objects whose chunk record's template has component 0x71246D6D |

A piece flagged +0x18 bit 5, while settings byte 0x82DE698F is set, goes
to another system (0x8357F9B8) instead.

`DebrisChunk_Setup` 0x8220A9A8 builds a chunk's model from its resource
(kind 0x5B724250, types 2 or 4) when it wakes, works out whether it is
small (`Model_RadiusScaled` below 4 m, or 10 m) and pools it. A chunk
that can't be built is marked failed (`DebrisChunk_Fail` 0x8220A928).

## Hiding, fading and disposal (recovered code)

- **Hidden list** (64 objects, `Debris_Hide`): a hidden object is
  flagged hidden (0x80 in its state) and kept in a hash set. When the list
  is fuller than the limit at 0x83133ED8, `DebrisHidden_Trim` scores each
  object (`Object_ScoreNotRiding` 0x8220A3F8) and disposes of the
  highest scores first, never one scored below 0:
  - -1 for an object linked to another (riding), and for one a player
    can see unless its 0x8365726C component has +0x130 set and +0x308
    above 3;
  - otherwise its distance score (0x822669F8), times 1000 when no player
    can see it (`Players_NoneSee` 0x822080C8, a 2 m sphere).
- **Fades** (`DebrisFade_Add` 0x82209FA0): up to **4** objects fade over
  **10 s**; with all four in use the object is hidden at once. Each frame
  the time counts down; in the last second the model's alpha follows the
  time left; at 0 the object is disposed of.
- `Debris_Dispose` 0x8220A670 removes the object (table 0x836576AC;
  Inferred: the delete queue) and drops it from the hidden list.

## The queues (recovered code)

- The impact queue holds 0x5C-byte events with **8** subscriber bits
  (`ImpactQueue_Subscribe` 0x8220AF48, `ImpactQueue_Read` 0x8220ADE0,
  `ImpactQueue_Unsubscribe` 0x8220AFA0, `ImpactQueue_Compact`
  0x8220B730).
- The event bus has **16** subscriber bits (`EventBus_Subscribe`
  0x8220B200, `EventBus_Unsubscribe` 0x8220B258, `EventBus_Compact`
  0x8220B7C0; reading is `EventQueue_Read`, see
  [streaming.md](streaming.md)).
- A 128-entry object hash set (`ObjSet128_Has` 0x8220B338, `_Add`
  0x8220B378, `_Remove` 0x8220B850, `_Init` 0x8220B3D8) backs the hidden
  list.

## The port today

| What | 360 | Rust |
|---|---|---|
| `Type` 3 (death) records | pieces from the box surface, viewer side, lower half | the same for pickups (`m2-alpha` `scene.rs`, from 0x82208208 / 0x82208130) |
| Wreck chunks | pieces from the box surface, launched outward from the centre | from the vehicle's middle, rising at an invented angle |
| `MinChunkTime` / `MaxChunkTime` | when an impact's pieces appear after the hit | read as how long a chunk lasts |
| Impact debris (`Type` 0 and 1) | timed spawners at the hit point, 140 degree cone round the normal | not found |
| `Type` 2 (event 0x87D3B9A1) | box spawn | not found |
| Launch | speed x mass impulse, spin -pi..pi x mass | speed from the record, invented spin (`LOOSE_SPIN`) |
| Lifetime | none: pools of 40/64/8/40/20 dispose by weight; 4 fades of 10 s | a lifetime per chunk, and an invented total cap |
| Five-frame spread | piece i waits i mod 5 frames | all at once |

## Port checklist

1. Read `MinChunkTime` / `MaxChunkTime` as the spawn window after the
   trigger, not as lifetimes.
2. Add impact debris: on an impact, look up the interaction's template,
   run its `Type` 0 records (and `Type` 1 once the part is broken) as
   timed spawners at the hit point, each piece in a 140 degree cone round
   the hit normal.
3. Start wreck chunks on the box surface (viewer side, lower half) and
   launch them outward from the centre, as the pickups already do.
4. Replace the chunk lifetime and the invented total cap with the five
   pools and their caps (the weighing is in GAPS P7).
5. Spread each batch over five frames.
6. Run `Type` 2 records on event 0x87D3B9A1.

## Measurement

Coverage: 41 functions named (tag `debris-2026-12-02`); 35 are new:
6,237 to 6,272 of 38,832 functions (16.1% to 16.2%).

For the port: in one fixed scene, shoot a crate and blow up a car. Count
the pieces made per event, when each appears after the hit, and how many
are alive after 30 s, before and after items 1-4.

## Still open

- Which of the impact's two key words (+0x50, +0x54) is the row and
  which the column of the damage table (Inferred: the struck
  `ModifierKey` and the round's `DamageKey`, as in `Hit_Apply`).
- Which object 0x831345C8 is (the viewer; Inferred: the camera).
- Who calls `DebrisFade_Add`.
- Which text hashes to 0x87D3B9A1.
- The rest of the block (0x8220BB80-0x8220D000) is a time-sliced zlib
  ("1.2.3") reader of `sges` segments and a lock-free queue. It is not
  part of the debris manager and is not covered here.
