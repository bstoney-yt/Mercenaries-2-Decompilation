# Downloadable content packages and the online event queue

This page covers the uncited functions of 0x82448000-0x8244A85F of the
Xbox 360 program (and one thunk at 0x82429AB8): how the game finds and
reads downloadable content packages, the online event queue, and the
start of the network glue. The rest of 0x8244A860-0x8245FFFF (294
functions) is co-op network replication (`PgSysNet*` systems, bit-packed
positions and rotations, safe enter/exit, join callbacks) and is left
for the co-op work, which is parked.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `dlc-2026-12-03`). Achievements themselves are in
[progression.md](progression.md).

## Summary

- Traced: **each DLC package has a `package.cfg`.**
  `Dlc_LoadAllPackages` 0x8244A338 walks the installed content list
  (up to 256 entries of 0x210 bytes), mounts each one as the `DLC`
  drive, and reads `DLC:\package.cfg` with `Dlc_ReadPackageCfg`
  0x8244A608. The file must be under 2,000 bytes. Its keys (matched by
  the engine's lower-case name hash; names recovered by hashing):

  | Key | Stored | Use |
  |---|---|---|
  | `datafile` | string, 127 chars | the package's data file; a package without it is rejected |
  | (hash 0xCE4C0F41) | string, 127 chars | shown in the shell (Open: name) |
  | `description` | string, 127 chars | shown in the shell |
  | `valid` | true/false | |
  | `day`, `month`, `year` | integers | the package date, shown in the shell |

- Traced: after reading the file, the loader builds `DLC:\<datafile>`
  and checks it opens; if not, the entry is marked unusable. Then it
  sends the entry's strings and date to the shell movie when the shell
  is in state 3.
- Traced: `Dlc_MountEntry` 0x8244A1F8 mounts one entry by index
  (entries of 0x134 bytes in the content list) and repeats the same
  checks; `Dlc_CheckServerFile` 0x82449C48 and
  `Dlc_CheckAllServerFiles` 0x8244A0C8 look for `<name>.doh` files
  (`%s\%s.doh`, `server`). Open: what a `.doh` file holds.
- Traced: `Dlc_RefreshAvailable` 0x82449E08 enumerates content twice
  (two content kinds), and tells the shell movie whether any is present
  (`DLCAvailable`).
- Traced: **online event queue** 0x832550B8: the usual reader-bit queue
  (`OnlineQueue_Read`/`AddReader`/`RemoveReader`/`Compact`).
  `NetMsgQueues_DrainAll` 0x82449AF0, called every frame from
  `Game_FrameUpdate`, drains it in records of 0xD0 bytes and the
  network message queue 0x83242C20 in records of 0x120 bytes.
- Traced: `Achievements_IsKnownName` 0x824489E8 checks a name against
  a table of 64-byte names at 0x82F15DA0 (an empty name is never
  known).
- Traced: `NetId_Resolve` 0x82449140: an object id with bit 1 clear is
  the id itself (shifted right 2); with bit 1 set it indexes a 512-entry
  table of the network object manager.

## The rest (recovered code)

- `NetPeers_BroadcastEvent` 0x82448D28, `NetPeers_QueueEvent`
  0x82448F70 and `NetEventList_Add` 0x82448FE8: a list of up to 64
  pending network events (0x60 bytes each).
- A table of 256 network handlers at 0x82C07890
  (`NetHandlers_FrameUpdate` 0x824495C8 calls each handler's update when
  a flag bit is set; the bit and the method differ on the host).
- `Mem_FreeThunk` 0x82429AB8.

## The port today

| What | 360 | Rust |
|---|---|---|
| DLC packages | `package.cfg` per package, `datafile` required | none; the port reads only the installed data files |
| Online queue | drained every frame | none (single player) |

## Port checklist

1. None for single player. If the port later loads add-on content, read
   `package.cfg` with the keys above and reject a package that has no
   `datafile` or whose data file does not open.

## Measurement

Coverage: 32 functions newly cited (all named, tag `dlc-2026-12-03`):
9,606 to 9,638 of 38,832 functions (24.74% to 24.82%). Every
non-network function of 0x82448000-0x8245FFFF is now cited.

## Still open

- The key with hash 0xCE4C0F41 (a display string; not `title` or
  `name`).
- What `.doh` files are.
- The 294 co-op network functions of 0x8244A860-0x8245FFFF.

## Every function (address and name)

0x82429AB8 `Mem_FreeThunk`, 0x824489E8 `Achievements_IsKnownName`, 0x82448A70 `OnlineQueue_Read`, 0x82448BF0 `OnlineQueue_AddReader`, 0x82448C48 `OnlineQueue_RemoveReader`, 0x82448D28 `NetPeers_BroadcastEvent`, 0x82448ED8 `OnlineQueue_Compact`, 0x82448F70 `NetPeers_QueueEvent`, 0x82448FE8 `NetEventList_Add`, 0x82449140 `NetId_Resolve`, 0x824491A0 `NetHandlerTable_DeletingDtor`, 0x82449238 `NetHandlerTable_Init`, 0x824492D8 `NetHandlerTable_Shutdown`, 0x824495C8 `NetHandlers_FrameUpdate`, 0x824496A8 `NetMsgQueue_DrainB`, 0x82449740 `DlcEntry_Clear`, 0x824497B8 `DlcState_ResetTimers`, 0x82449818 `NetHandler_DeletingDtor`, 0x824498A0 `DlcState_Init`, 0x82449998 `DlcState_Reset`, 0x82449A38 `NetOnlineHandler_Unsubscribe`, 0x82449A90 `NetOnlineHandler_Subscribe`, 0x82449AF0 `NetMsgQueues_DrainAll`, 0x82449BE8 `OnlineQueue_Post3736`, 0x82449C48 `Dlc_CheckServerFile`, 0x82449D50 `Dlc_EnumerateContent`, 0x82449E08 `Dlc_RefreshAvailable`, 0x8244A030 `Dlc_EnumerateB`, 0x8244A0C8 `Dlc_CheckAllServerFiles`, 0x8244A1F8 `Dlc_MountEntry`, 0x8244A338 `Dlc_LoadAllPackages`, 0x8244A608 `Dlc_ReadPackageCfg`.
