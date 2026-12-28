# Hibernation: which objects are simulated, and how they wake

What the 360 program does to decide which world objects are "awake"
(simulated, with bodies and AI) and which are hibernating, and how an object
moves between the two. Addresses are in the Xbox 360 program (base
0x82000000). Everything is described in our own words; no decompiler output is
reproduced. Evidence labels are from [README.md](README.md). Names in
`code font` are the names now given to these functions in the project's
Ghidra database (2026-12-01).

World streaming (terrain and sector loading, the `WaitForStreaming` game
state) is a separate system and is not covered here yet.

## Summary

- Every placed object sits in a **cell grid**. A job on another hardware
  thread tests each cell's objects against every **viewer** (each local
  player) once a frame and writes a list of objects whose awake set changed.
- An object is awake for a viewer when the **flat (x, z) distance** from its
  cell-quantised position to that viewer is less than its radius. The radius
  is **1.2 x `HibernationControl.Distance`** (default 100 m, so 120 m) in
  single player. There is no extra margin for going back to sleep.
- The main thread applies that list: objects nobody sees any more are
  hibernated at once; objects someone sees are **queued** and woken over
  the next frames under a **time budget**, each only when all of its
  components say they are ready.
- Attached objects (riders, cargo, parts) leave the grid and follow the
  object they are attached to.

## The template component (recovered data and code)

`HibernationControl` (schema `HibernationControl_Parse` 0x823F17D8, store
0x8365354C, per-object lookup 0x83653564, store set up in
`HibernationControl_StoreInit` 0x823B2150). Six bytes:

| Offset | Field | Type | Default |
|---|---|---|---|
| +0x0 | `Distance` | u16, metres | 100 |
| +0x2 | `Q2Distance` | u8 | 160 |
| +0x3 | `Q1Distance` | u8 | 60 |
| +0x4 | `Q0Distance` | u8 | 20 |
| +0x5 bit 7 | `Flags` | bool | 0 |
| +0x5 bit 6 | `NoDelOnHibernateIfPreplaced` | bool | 0 |

`Object.GetHibernationDistance` (0x82330DE0) returns `Distance`, or **-1**
when the object has no record (recovered code). The Q distances are copied
into the object's grid slot when it is added (`HibGrid_AddObject`
0x82278CD8), and they set its model's streaming level (see "The grid job"
below and [streaming.md](streaming.md)).

## Radius (recovered code)

`Hib_RadiusFor` 0x8227A4D8 and `HibGrid_QuantRadius` 0x822798A8, scales set
in 0x8226E3B0 and 0x82279480 (project notes, 2026-11-04):

- q = 1.0 (0.5 split-screen), k = 1/q, S = 1.2 (0x820C9BB8, kept at
  0x83632224).
- Ordinary objects: r = `Distance` x S x k, stored as 14 bits (max 0x3FFF).
- Objects with the cell flag (object record +0x1A bit 5):
  r = min(max(D, minR), k x D) x S, minR = k x 0x831341F4 (50 split-screen).
- Single player: r = 1.2 x `Distance` either way.
- Objects with a record in store 0x83655EA4 get radius **10,000**: in
  practice always awake (which component that store belongs to is not
  traced yet).

## The cell grid (recovered code)

- Object record (store 0x8365808C) +0x18, a u16:
  - bits 2-3: **state**. 0 = awake, 1 (0x4) = hibernating, 2 (0x8) = wake
    pending.
  - bits 4-15: cell index, 0xFFF when the object is not in the grid
    (attached to something).
- Cells are 0x1F0 bytes (array at 0x83134224, free list 0x83134228/
  0x8313422C, active list 0x82DBF058 with count 0x82DC2EDC). One cell holds
  up to **32** objects: guid (+0x00), viewer-awake byte (+0x80),
  quantised position (+0xA0), a flag byte (+0x120), three bytes (+0x140),
  radius u16 (+0x1A0), flag mask (+0x1E0), count (+0x1E4), cell key
  (+0x1E6) and a link to an overflow cell (+0x1E8).
- `HibGrid_QuantPos` 0x82279758: cell = (x, z) shifted by 0x836321F4, row
  length 0x836321F6; byte offsets inside the cell; a 10-bit height band
  between 0x83632220 and 0x83632222.
- `HibGrid_InsertObject` 0x82279920 runs the viewer test and inserts;
  `HibGrid_MoveObject` 0x82279CA0 updates a slot in place or re-inserts;
  `HibGrid_RemoveObject` 0x8227B030 swaps the last slot in and frees empty
  cells; `HibGrid_OnMoved` 0x8227B410 is the move callback.
- Viewers: `HibGrid_PublishFrame` 0x8227A8C0 fills the viewer list
  (0x83632234, positions 0x83632240, up to 4 players from 0x82467AB0),
  clears the change list and queues the per-frame test jobs, **5 cells per
  job** (lock-free ring 0x83133430).
- The jobs write 16-byte changes (guid, old viewer bits, new viewer bits) to
  0x82DC2EF0; `HibGrid_NextChange` 0x8227A630 iterates them.

## The grid job (recovered code)

`HibGrid_CellJob` 0x8285B860 runs once per active cell. It first finds the
cell's box distance to the nearest viewer (`HibGrid_CellViewerDistance`
0x8285AEE8). Then `HibGrid_TestCellSlots` 0x8285B030 recomputes each
slot's byte (cell +0x80):

- An object whose radius r is smaller than the cell's distance minus 7 m
  gets 0.
- **Low nibble, the wake bits.** A viewer's bit is set when the 2D
  distance is under r + **7 m**, and either under r or the object already
  has a band. So an object wakes inside r and goes back to sleep only past
  r + 7 m. The 7 m is the constant 0x820D329C. The radius scale 0x83632228
  is 1.0.
- **High nibble, the quality band (1 to 4).** It comes from the 3D
  distance to the nearest flagged viewer, compared with Q0, Q1 and Q2
  plus the bounding radius. It uses the same 7 m hysteresis. The table
  is in [streaming.md](streaming.md#object-models-the-quality-band). An
  object kept awake only by unflagged viewers gets band 1.

A changed byte is queued with `HibGrid_PushChange` 0x82279F28. Changes in
the low nibble wake or hibernate the object (next section). Changes in the
high nibble move its model's streaming level.

A slot (`HibGrid_AddSlot` 0x8227AEF8) holds:

- the guid;
- the quantised position;
- the Q2, Q1 and Q0 bytes (+0x140);
- the bounding radius (+0x1A0, from `Hib_GetBounds` 0x82278A50: model
  record +0x34, centre +0x84, radius +0x90);
- the byte above.

## The frame update (recovered code)

`Hib_UpdateFrame` 0x8225AE18, called from the frame update 0x8221E340:

1. **Changes.** For each change whose low nibble differs: new bits 0 →
   `Hib_HibernateObject` now. Otherwise (and not being removed, record +0x1A
   bit 4 clear) it is collected with a key from 0x823F84D0, sorted
   (0x8223FDA8), and handed to `Hib_RequestWake` with "defer" set, so it
   joins the pending queue.
2. **Pending queue.** Table 0x836580C4 (count 0x836580DC), sorted by its
   insertion sequence (`Hib_SortPending` 0x8225B6E8), so first in, first
   out. Each entry is checked with `Hib_CanWake`; a ready one gets flag 0x80.
   Ready entries are woken (`Hib_PlaceLinkedChildren`, `Hib_WakeObject`,
   removed from the table) while the timebase is under the frame's budget:
   **0x82BD21A4 x 0x82E80678 ticks**. 0x82BD21A4 starts at **1000**, grows
   by **300** each frame that leaves woken-ready work behind, and goes back
   to 1000 when a frame finishes the queue. (0x82E80678 is the ticks per
   unit; reading it as microseconds, 1 ms a frame, is inferred.)
3. **Watchdog.** The first pending object that is not ready is watched. If
   it is the same one as last frame, a counter goes up by 1 while the
   streaming reader has bytes outstanding, else to the next multiple of 64.
   At **0x200** it is checked again with "force" set; at **0x800** it is
   taken off the queue and hibernated. With the reader idle that is 8 and
   32 frames.
4. A second mode (byte 0x8313418A, with player 0's view from 0x8226E778)
   orders the wakes by each object's `Distance` and the viewer distance.
   When that mode is on is not traced yet.

## Wake and hibernate (recovered code)

- `Hib_RequestWake` 0x8225B5B8 (obj, ?, defer, a4, a5): runs
  `Hib_ComponentsPreCheck` 0x8225A030 (each component manager's vtable
  +0x0C, over the object and its attached objects; what it checks is
  inferred). If that marks the object (0x82F0D268), it is hibernated
  instead. Else, not deferred and `Hib_CanWake` → woken at once; else
  `Hib_QueuePendingWake` 0x8225AD38. Called from nine places, including
  `Player.SetOutfit`.
- `Hib_CanWake` 0x8225A368 (obj, force): false when any registered
  component manager that takes part (flag 0x82F0D270[i], from its vtable
  +0x14) answers vtable +0x10 false for this object, or when an attached
  object can't wake.
- `Hib_WakeObject` 0x8225A6F0: only from state 0x4. Wakes the attached
  objects first (five link stores: 0x83656008, 0x83656100, 0x83653DF8,
  0x836540FC, 0x83656B58), then calls vtable +0x18 of each component
  manager the object has (bit set in its 0x836512A4 mask), puts its
  transform back into 0x83658074 and sets 0x2000 in its 0x83658140 record.
- `Hib_HibernateObject` 0x82259B78: from any state but awake-and-idle.
  Removes it from the pending queue, calls vtable +0x1C of its component
  managers (two lists: 0x82F0D470 and 0x82F14EC8), hibernates attached
  objects, and releases its 0x83657D44 record (0x8225AAC0).
- `Hib_RegisterComponentManager` 0x8225AC30 adds a manager (id at +8, under
  0x200) to 0x82F0D470; the runtime type registry 0x82405920 registers them
  (each manager and its methods: [runtime-managers.md](runtime-managers.md)).
- `Obj_RemoveHibernate` 0x8225ACB8 is the `Object.Remove` path: it marks the
  object (+0x1A bit 4) and hibernates it.

## Attached objects (recovered code, names partly inferred)

Five pairs of callbacks, one per link kind: `HibLink_OnAttach0..4`
(0x8227B4B0, 0x8227B7C8, 0x8227BAE0, 0x8227BDF8, 0x8227C110) and
`HibLink_OnDetach0..4` (0x8227B6B0, 0x8227B9C8, 0x8227BCE0, 0x8227BFF8,
0x8227C310).

- Attach: the child leaves its cell and takes the parent's state. An awake
  child of a hibernating or pending parent is pre-checked, and queued when
  the parent is pending. The parent's radius is written to the whole
  attached tree (`HibLink_SetRadiusTree0..4`, 0x8227C670 to 0x8227C830).
- Detach: the child goes back into the grid at its own position with its
  own radius.

## The port today

| What | 360 | Rust (`main`) |
|---|---|---|
| Wake radius, script objects (`m2-game` `update_hibernation`) | 1.2 x `Distance`, flat, per viewer; 100 m (0x820D9F18) without a record | 1.2 x the scripts' `Distance`, else the placed object's own record, else its template's, flat; 1.2 x 100 m without one (2026-12-11) |
| Margin before sleeping again | 7 m (0x820D329C) | 7 m (ported 2026-12-09) |
| Wake radius, goods (`m2-alpha` `game.rs`) | 1.2 x `Distance` | 1.2 x `Distance` (ported) |
| Vehicles the scripts have (`m2-alpha` `mission.rs`) | bodies while awake | loaded within 1.2 x `Distance`, or 300 m if that is farther (invented); once loaded only those on a layer's own patrol stop as they sleep (2026-12-27, [gaps/oilcon002-armoured-trucks.md](gaps/oilcon002-armoured-trucks.md)) |
| `Object.GetHibernationDistance` without a record | -1 (0x82DE896C) | -1 (2026-12-11) |
| Wake timing | queued, budgeted, waits for components to be ready | queued first in first out with the 1000 + 300 budget and the 0x200/0x800 watchdog (`m2-engine` `hibernation.rs`, `m2-game` `update_hibernation`, 2026-12-09); a vehicle whose model is being read waits for it (2026-12-11; below) |
| Attached objects | follow the parent | riders take their vehicle's state and carried weapons their holder's, down the chain (2026-12-09) |
| Template `Distance` for script objects | read per template | read per template (placed-as, else the object's name) |
| A sleeping vehicle's model | request released (`ObjModel_ReleaseTree` 0x8226D968 when its band drops to 0); the shared model and its parts' textures freed at the last holder | ported (`m2-alpha` `Scene::hibernate_vehicles`): buffers and material holds let go past 1.2 x `Distance` + 7 m, read again inside 1.2 x `Distance`; at most 4 read at once (invented, in place of the wake budget) |

Porting this is a contained job: one radius rule for every object (from
the template records `m2-engine::population::hibernation` already reads),
a pending queue with a per-frame budget, and "attached objects follow the
parent". The component managers' ready checks would map to our own
systems (bodies built, models loaded).

## Ready checks (recovered code, 2026-12-11)

`Hib_CanWake` 0x8225A368 asks each registered component manager whose
participation flag is set (the manager's vtable +0x14, stored at
0x82F0D270[i] by the register function 0x8225AC30) and whose component the
object has (its bit in the object's component mask, store 0x836512A4) to
answer vtable +0x10 for the object; any false holds the wake. Then each
attached object (link stores 0x83656008, 0x83656100, 0x83653DF8,
0x836540FC, 0x83656B58) must pass the same test.

The managers are registered in one list by 0x82405920 (100 of them). 17
take part: `RtDebris`, `ScrubObject`, `Pickup`, `WeaponProjectileBase`,
`EntranceParameters`, `HumanAnimationSystem`, `VehicleAnimationSet`,
`AnimationResponse`, `RuntimeScrub`, `TerrainObject`,
`LowResTerrainObject`, `LightObject` and `FlareObject` (these two always
ready), `ObjectScript`, and three not named in the program. Each check
asks the resource manager (0x82846620) whether the resources its record
names are resident (state 2 or 4): models (type 0x5B724250), animation
tables, scripts. The rest answer false at +0x14 and are never asked.

In the port the components' resources are read when the object is placed,
except a sleeping vehicle's model, which is let go and read again on
waking (`Scene::hibernate_vehicles`). So the one check that can fail here
is that one: `Scene::unready_guids` names the vehicles whose model is
being read, `ScriptWorld::unready` holds them, and `update_hibernation`
leaves them pending until it is in (the watchdog forces them as the 360's
does). Inferred: that the port's other components, read up front, would
always answer ready.

## Still open

- Which code reads the `Flags` bit.
- What the viewer flag 0x83632230 tests (+0x24 set, +0x3C clear on the
  player record).
- The key 0x823F84D0 that orders new wakes, and when mode 0x8313418A is on.
- Which component owns store 0x83655EA4 (the 10,000 m radius).
- The component managers' vtable +0x0C/+0x10/+0x18/+0x1C methods, one by
  one.
- Which link kind each of the five callback pairs serves.
