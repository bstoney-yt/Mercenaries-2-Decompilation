# Streaming: how the 360 loads the world while you play

How the 360 program decides what to read from the game's archives, in what
order, and what the loading screen waits for. Addresses are in the Xbox 360
program (base 0x82000000). Everything is described in our own words; no
decompiler output is reproduced. Evidence labels are from
[README.md](README.md). Names in `code font` are the names now given to these
functions in the project's Ghidra database (2026-12-01).

Which objects are simulated near the player is a separate system,
[hibernation.md](hibernation.md).
What is drawn from what is loaded (model LODs, stand-in objects, terrain
fade and the low-resolution terrain) is on [lod.md](lod.md).

## Summary

- Everything the game streams (layers, models, textures, terrain, sound
  banks) is a **resource** in one resource manager, the object at
  `*0x82E7DDE8`. A resource is named by two hashes: its name and its type
  (a layer's type hash is 0xE6B81A54).
- Levels are the archives' **quality tiers**: every block is tagged
  `_Q3` (coarsest) to `_Q0` (finest), and an asset has up to one block per
  tier. Code asks for a resource at a level and keeps a reference count per
  level. The resource's level is the lowest level anyone holds, and the
  blocks for that level and every coarser one are queued.
- A read's **priority is authored in the archive**: each block's `P` value,
  which is always 3 minus its tier (Q3 blocks are P0 and read first, Q0
  blocks are P3 and read last).
- Each frame the manager starts reads in **priority order**, under a cap on
  bytes in flight and a cap on reads in flight. It commits finished reads
  when the GPU heaps have room.
- The loading screen waits until no player's streaming focus moved, the
  read queues are empty, and the hibernation change list is empty, for 10
  ticks in a row.

## The resource manager (recovered code)

Manager object `*0x82E7DDE8`, lock 0x82E7DDD4, block store `*0x82E7DDF0`
(the open archives).

| Offset | What |
|---|---|
| +0x004 | default type handler |
| +0x008.. | type handlers, one per entry of the type-hash table |
| +0x408 | type-hash table, 256 entries |
| +0x808 / +0x814 | pending reads (list, count) |
| +0x818 / +0x824 | reads in flight (list, count) |
| +0x828 / +0x834 | finished reads waiting to commit (list, count) |
| +0x83C / +0x844 | retry list (list, count) |
| +0x4C350 | budget: bytes in flight |
| +0x4C354 | bytes in flight, last frame |
| +0x4C358 | cap: reads in flight (byte) |
| +0x4C35A, +0x4C35B | "out of memory" flags from the last frame |
| +0x4C35D | skip the commit pass |
| +0x4C364 | last started read's block id |
| +0x4C368 | bytes reserved for reads not yet committed |
| +0x4C36C | extra memory to keep free |

Requests and references:

- `ResMgr_Find` 0x82846620 / `ResMgr_FindLocked` 0x82846150: look the
  type hash up in the table at +0x408, then ask that type's handler
  (vtable +8) for the resource. 173 callers.
- `ResMgr_Request` 0x828477C0 / `ResMgr_RequestLocked` 0x82847620: find or
  create (0x82845B78) the resource and add a reference at a level (vtable
  +0x30). A new resource queues its blocks.
- `ResMgr_Release` 0x82846D48 / `ResMgr_ReleaseRes` 0x82846098: drop a
  reference (vtable +0x34); with none left the resource is unloaded and
  freed. `ResMgr_ReleaseAll` 0x82846DB0 drops every reference.
- `ResMgr_Reload` 0x828465E0; `ResMgr_MarkUnload` 0x82846EC8.
- `Res_MoveRef` 0x82847B40 moves a reference from one level to another.
  The resource keeps four u16 counts (+0x0C, +0x0E, +0x10, +0x12, levels 0
  to 3); its level, in +0x16 bits 10-12, is the lowest level with a count
  (4 when none). A change re-queues blocks and tells the resource (vtable
  +0x40).
- `ResMgr_QueueBlocks` 0x82846BD0 walks the levels from 3 down to the
  requested one and asks the block store for each block's state
  (`BlockStore_BlockState` 0x82849270): 0xFF means the archive has no such
  block (resource state 3, missing); 0 means not loaded, so a read request
  is made (0x82848F28) and appended to the pending list; 4 means it is being
  dropped, so it is kept instead (0x82849180).

Resource states seen at +0x14: 0, 3 (missing), 4 (unloading). The
meaning of the other values is not traced yet.

## The frame (recovered code)

- `ResMgr_Pump` 0x82847740, called from the frame update 0x8221E340 and
  from the loading states:
  1. `ResMgr_CommitReady` 0x828473E0: finished reads in state 2 are
     committed, lowest priority value first.
  2. frees memory (0x828459D8) when +0x4C36C asks for it;
  3. `ResMgr_StartReads` 0x82846768 (below);
  4. `ResMgr_RetryList` 0x828474E8: done or failed requests leave the retry
     list, the rest go back to pending;
  5. 0x82846020.
- `ResMgr_Update` 0x828476F8 (from 0x822716B8, also in the frame update):
  `ResMgr_CollectFinished` 0x82846FD0 moves reads whose state is 2 to the
  finished list, then `ResMgr_CommitLoaded` 0x82847078 drops blocks no
  longer wanted, re-queues those that failed or don't fit
  (`ResMgr_FreeMemory` 0x82845908: the smallest free block of the
  `DeviceHeap` and `MainDeviceHeap`, less a 256 KB reserve and +0x4C36C),
  and commits the rest.

## Which read goes next (recovered code)

`ResMgr_StartReads` 0x82846768:

- Adds up the sizes (+0x4C) of everything in flight or waiting to commit.
- While that is under the byte budget +0x4C350 and fewer than +0x4C358
  reads are in flight, it picks the pending request with the **lowest
  priority value** (request +0x18). Requests whose block went away are
  dropped as it goes. With mode byte 0x8313418A clear, a tie at the same
  level goes to the request whose block id is the smallest one above the
  last one started (+0x4C364), so reads go forward through the archive.
- `ResMgr_StartRead` 0x82846478 reserves memory and opens the read. When
  memory is short it sets +0x4C35A/+0x4C35B and stops for this frame.
- With reads already in flight, a request bigger than half of the free
  memory waits.

Read request fields used: +0x18 priority value, +0x1C level, +0x20
reference weight, +0x3C archive id, +0x4C size, +0x50/+0x54 sizes, +0x58
block id, +0x5A level index.

## Priority and levels in the archives (recovered code, checked on the data)

- The archive object (`Archive_OpenStep` 0x82848C40) reads the 0x48-byte
  header, the INDX table (12 bytes a block) and the ASET table (16 bytes
  an asset), and hashes the assets by name (`Archive_BuildAssetHash`
  0x828489E0). These are the tables `m2-assets` `wad.rs` already parses.
- An ASET record's four u16 block indices are the asset's blocks **for
  levels 0, 1, 2 and 3**; the last one (the field `wad.rs` calls "block
  index") is level 3, and 0xFFFF means the asset has no block at that
  level. This replaces "further block indices, meaning unknown". Checked
  on `vz.wad`: every one of its 30,645 assets has a level-3 block, and for
  every slot that is filled (5,537 level 0, 8,449 level 1, 10,798 level 2)
  the block's path ends in the matching `_Q0`, `_Q1` or `_Q2`.
- `Archive_MakeReadReq` 0x828486B0 makes the read for an asset at level L
  from the block of level max(L, the asset's finest level). `ReadReq_Init`
  0x82849848 copies the block's fields into the request: the 4-bit
  priority value goes to +0x18, the level to +0x5A, the block id to +0x58.
- The priority value is a 4-bit field of the INDX record. On the PC's
  `vz.wad` it is bits 8-11 of the u16 at +6 (the field `wad.rs` calls
  "unknown"). For all 11,370 blocks it equals the `P` number in the
  block's path (`..._P003_Q0.block`), and P = 3 - Q every time: 3,581
  blocks are P0/Q3, 1,762 P1/Q2, 3,001 P2/Q1 and 3,026 P3/Q0. Which bits
  the 360 reads in its own big-endian copy matched this; the PC location
  was found by comparing with the paths.
- So the read order is: coarse tiers first, and within a tier forward
  through the archive (the tie rule above).
- Who asks for which tier: see the next section.

## Who asks for which level (recovered code)

Every request goes through one of two doors:

- `ResMgr_Request` 0x828477C0 (level as an argument) and `ResMgr_Release`
  0x82846D48;
- a 12-byte **request handle**: `ResReq_SetAsset` 0x828478A8,
  `ResReq_SetLevel` 0x82847968, `ResReq_Submit` 0x82847810 and
  `ResReq_Release` 0x828476C0. Byte +8 holds the level in bits 5-7, a
  category in bits 2-4 and "submitted" in bit 1. A new handle starts at
  level **3**. Changing the level of a submitted handle adds the new
  level's reference before it drops the old one, so nothing unloads in
  between.

Both end in the resource type's vtable: **+0x30 adds a reference at a
level, +0x34 drops one**. Those are the slots an earlier note called
"0x820CC078 +0x20/+0x24"; that vtable starts 0x10 bytes earlier, at
0x820CC068. Every resource type with levels points both slots at
`Res_AddLevelRef` 0x82847D98 and `Res_DropLevelRef` 0x82847E50. Nothing
else calls them.

All 54 calls to `ResMgr_Request` were read. 51 pass level **3**. These
include the layers, the scripts' imports, the renderer types and the sound
banks. The other three are:

- 0x821EC308, which reads a model (type 0x5B724250) at level **0** and
  walks its contents once. What it builds is not traced.
- 0x8224A0C8, which takes a shared resource's first asset at level **1**
  and its other assets at level 3. Which system this is is not traced.

Only four functions change a handle's level:

1. **Object models, by distance** (`ObjModel_SetLevelTree` 0x8226D6B0,
   from the frame update 0x8221E340). This is the main user of the fine
   tiers. It is described below.
2. **`Object.AddQualityRef`** (0x82333050), from the scripts.
3. `ObjModel_RequestTree` 0x8226DC38, when a model is first requested.
4. **Parts follow their owner** (`ResParts_SetLevel` 0x8256E970). When a
   resource's level changes, the manager tells it through vtable +0x40.
   Three resource types (vtables 0x820CB500, 0x820CA1D0, 0x820CB8E8) then
   set the same level on the request handles of all their parts (0x170
   or 0x210 bytes each, handles from part +0xA4). So a model's textures
   and sub-meshes load at the model's tier.

Everything else stays at Q3.

### Object models: the quality band

The hibernation grid (see [hibernation.md](hibernation.md)) keeps one byte
per object. The low nibble holds the viewers that keep it awake. The high
nibble holds a **quality band** from 0 to 4. The grid job
`HibGrid_TestCellSlots` 0x8285B030 recomputes the band every frame, and
each change is queued as (object, old byte, new byte).

When the band changes, the frame update 0x8221E340 does one of three
things:

| Change | What it does |
|---|---|
| new band 0 | releases the model request (`ObjModel_ReleaseTree` 0x8226D968) |
| old band 0 | creates the request at level 4 - band (`ObjModel_RequestTree`) |
| otherwise | sets the level to **4 - band** (`ObjModel_SetLevelTree`) |

All three also apply to every attached object (the five attach link
stores). The model request is kept in store 0x836564C0. Its asset comes
from store 0x836511A4 (type 0x5B724250), or else from store 0x83655EA4
(type 0x7C569307).

**The band.** The band is computed from the object's template
`HibernationControl` (`Q2Distance`, `Q1Distance`, `Q0Distance`; defaults
160, 60 and 20 m), its model's bounding radius R (model record +0x90) and
d. d is the 3D distance to the nearest player viewer:

| d | Band | Level |
|---|---|---|
| under Q0 + R | 4 | 0 (`_Q0`, finest) |
| under Q1 + R | 3 | 1 |
| under Q2 + R | 2 | 2 |
| farther, but the object is awake | 1 | 3 (`_Q3`) |
| the object is asleep | 0 | released |

- Going to a coarser band waits until d is **7 m** past the edge (the
  hysteresis 0x820D329C).
- Only viewers flagged in 0x83632230 count for d. A viewer is flagged when
  a second test on its player record passes (+0x24 set, +0x3C clear; what
  that test means is not traced).
- An object that only unflagged viewers keep awake gets band 1.

With the defaults, a 2 m object is at Q0 within 22 m, Q1 within 62 m, Q2
within 162 m, and Q3 out to its wake radius (1.2 x `Distance`).

## Scripts: layers and assets (recovered code)

`Pg_LayerOrAssetRequest` 0x82336170 is shared by `Pg.LoadLayer`
(0x82335C60), `Pg.UnloadLayer` (0x82335DF8), `Pg.ReloadLayer` (0x82335FC8)
and `Pg.LoadAsset`/`UnloadAsset`/`ReloadAsset`. Mode 0 requests the
resource at level 3, mode 1 releases it, mode 2 reloads it. `Pg.LoadLayer`
then marks the layer resource: +0x18 bit 7 when its second argument (a
"static" flag, inferred from `Pg.IsStaticLayer`) is true, else bit 5.
`Pg.UnloadLayer` only releases a layer with bit 7 set, unless byte
0x831342BE is set. In a networked game the request goes through 0x8230AD60
and a 900-entry layer sync table (0x8245EF90, 0x8245F590) instead.

## The loading wait (recovered code)

`State_Loading_Update` 0x8220FEC8 counts quiet ticks. (Correction 2026-12-02: the state list shows this is the update of state 0x6D19FA15, not of `Loading` 0x96FB0F27; see [game-flow.md](game-flow.md).) A tick is quiet when:

- no live player's streaming focus moved (the player record at
  0x831345C8, 0x620 bytes each, +0x200 points at the focus; positions at
  +0x18 and +0x38),
- this reader has no unread events on the event bus 0x835A7A10,
- the hibernation change count 0x82DC2EF4 is 0, and
- the resource manager has nothing pending (+0x814) and nothing in
  flight (+0x824).

After 10 quiet ticks the players are let go and the game pushes
`WaitForStreaming` 0x7E289119 (already ported; see `m2-alpha` `cover.rs`).

## Corrections to earlier notes

- 0x8227CD38 is not the streaming reader. It polls XNotify for storage
  device and sign-in changes (`Storage_NotifyPoll`, with
  `Storage_HandleNotify` 0x8227CE18 and `Storage_RescanUsers` 0x8227CF70).
- 0x835A7A10 is not a pending-object queue. It is an event bus
  (`EventQueue_Post` 0x82256200, `EventQueue_Read` 0x8220B080) of up to
  0x4000 8-byte events, each with a mask of the subscribers that haven't
  read it yet. The VO system is one subscriber (0x822781A0).
- 0x8227E268 (`Install_CacheWads`) caches `vz.wad`, the language wad,
  `loading.wad`, `shell.wad` and `ambience.pws` on the console's utility
  drive. That only matters for loading speed.
- The resource manager at 0x82845900-0x8284A000 sits inside the range
  [coverage.md](../coverage.md) calls "Pal sound engine". The sound engine
  ends around 0x82845000.

## The port today

| What | 360 | Rust (`main`) |
|---|---|---|
| What is streamed | every resource, by level and priority | the island's tiles, vehicles, props and world pieces near her (`m2-alpha` `game.rs` `streaming_busy`) |
| Read order | P value from the archive (coarse tiers first), forward through the archive on ties | P from the archive, then nearest on ties (#935, `read_order`; the 360's archive tie behind `M2_STREAM_ORDER=archive`) |
| Quality tiers | four per asset (Q3 coarse to Q0 fine), referenced per level | the band rule and each template's Q distances are ported (`m2-engine` `population::quality_band`, `quality_distances`, `quality_level`); loading still takes every tier |
| Who asks for fine tiers | object models by distance (band table above), `Object.AddQualityRef`, parts following their owner; everything else Q3 | object models by band (`props.rs` `band_levels`), `Object.AddQualityRef` (2026-12-11), parts with their model; cells and tiles within the port's own radius at Q3 |
| Limits | bytes in flight, reads in flight, free GPU heap | reads and bytes in flight (#935; invented values: 6 reads, 64 MB); no GPU-heap check |
| Loading wait | 10 quiet ticks (above), then `WaitForStreaming` | ported in `cover.rs`, with the port's own "quiet" test |
| Loading screen's wipe back | not traced for the scripts' take-down | waits for 10 quiet updates or 30 s (below) |

### When the wipe back may start

Issue 1547. The port's screen wiped back as soon as nothing asked for it:
the cover dropping, the scripts' `Net.SetLoadingScreen(false)` or their
`GlobalFadeFromBlack`. None of the three looked at what was still loading
near her, and the cover's own `WaitForStreaming` counted its 10 frames
whether or not anything loaded.

Now (`m2-alpha` `loading.rs` `Cycle::update`) a screen that is no longer
wanted stays up until 10 updates in a row find nothing loading
(`streaming_busy`), or 30 s have passed since it was let go. A screen
already quiet for 10 updates wipes back at once.

A move of hers starts that count again, as a moved streaming focus does in
the wait above, and it goes on only once streaming has run at the new place:
the scripts' move and take-down run before the frame's streaming, so on that
frame "nothing loading" still describes the old place.

The cover's `WaitForStreaming` (`cover.rs`) ends once it has counted more
than 10 updates and nothing is loading on that one, or past 30 s. The 10
need not all be quiet ones; that is how the scripts' wait
(`m2-game` `streamed_in`) already reads 0x8220F0D0.

The count of 10, the 30 s limit and the reset on a moved focus are
**recovered code** (above and [game-flow.md](game-flow.md)). Whether
0x8220F0D0 wants its 10 updates quiet in a row is **Inferred** (that it does
not). Applying the quiet count to the screen's wipe back whoever takes it
down is **Inferred**.

The PC port reads from a disk and has far more memory, so the read caps and
heap checks don't need porting as they are. The parts that change what the
player sees are the levels (what is wanted at all, and how soon) and the
priority order.

## Porting it

What the port needs is now known:

1. Read each asset's four level blocks and each block's P value from the
   archive tables (`wad.rs` has the bytes; it only needs to name them).
2. Keep a reference count per level per resource. Load the blocks for the
   lowest referenced level and every coarser one, and unload a level's
   block when no one holds that level or a finer one.
3. Order the reads by P, then forward through the archive.
4. Ask for Q3 by default. Move each object's model to a finer level by
   its band (the table above), with the 7 m hysteresis, and give its
   parts the same level.

The PC reads from disk with plenty of memory, so the byte and count caps
and the GPU-heap check can stay generous (invented values, to be listed).

## Still open

- What 0x821EC308 (one model at Q0) and 0x8224A0C8 (first asset at Q1)
  belong to.
- What the viewer flag 0x83632230 tests on the player record.
- The type handlers registered in the table at +0x408, one by one.
- Terrain: its renderer types ask for Q3 only, so its finer blocks
  (`..._P003_Q0`) must come through an owner's level or an object's band.
  Which one is not traced (`TerrainMeshRenderable`, 0x821F5270).
- Where the player's streaming focus (+0x200) is set.
