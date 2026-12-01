# Streaming: how the 360 loads the world while you play

How the 360 program decides what to read from the game's archives, in what
order, and what the loading screen waits for. Addresses are in the Xbox 360
program (base 0x82000000). Everything is described in our own words; no
decompiler output is reproduced. Evidence labels are from
[README.md](README.md). Names in `code font` are the names now given to these
functions in the project's Ghidra database (2026-12-01).

Which objects are simulated near the player is a separate system,
[hibernation.md](hibernation.md).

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
- Who asks for the finer tiers: most code requests level 3 (layers,
  scripts' `SYS.DYNAMIC_IMPORT` 0x82305F88, several renderer types at
  0x821F3258, 0x821F4F08, 0x821FAAC0, 0x821FE638). Finer levels are added
  and dropped through `Res_AddLevelRef` 0x82847D98 and `Res_DropLevelRef`
  0x82847E50, which a resource handle exposes as vtable 0x820CC078 slots
  +0x20 and +0x24 (`ResHandle_AddLevelRef` 0x82202DB0,
  `ResHandle_DropLevelRef` 0x82202DF8). Who calls those slots, and from
  what distance, is not traced yet. Terrain is the likely user: its block
  paths are quadtree cell names (`c30808-c20348-c10000-c00000_P003_Q0`).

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

`State_Loading_Update` 0x8220FEC8 counts quiet ticks. A tick is quiet when:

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
| Read order | P value from the archive (coarse tiers first), forward through the archive on ties | the port's own order |
| Quality tiers | four per asset (Q3 coarse to Q0 fine), referenced per level | not used |
| Limits | bytes in flight, reads in flight, free GPU heap | none |
| Loading wait | 10 quiet ticks (above), then `WaitForStreaming` | ported in `cover.rs`, with the port's own "quiet" test |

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

The PC reads from disk with plenty of memory, so the byte and count caps
and the GPU-heap check can stay generous (invented values, to be listed).

## Still open

- Which code adds level 0-2 references (the vtable slots above), and at
  what distance. This decides how far out fine terrain and models load.
- The type handlers registered in the table at +0x408, one by one.
- Terrain: which resources the terrain renderer asks for as the player
  moves (`TerrainMeshRenderable`, 0x821F5270), and at what level.
- Where the player's streaming focus (+0x200) is set.
