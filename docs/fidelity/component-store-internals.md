# Component stores: hash index, paging, iterators and the registry lists

This page covers the uncited functions of 0x823D8000-0x823DFFFF of the
Xbox 360 program: the inside of the component record stores of
[components.md](components.md), the iterator pool, the table registry's
lists, the object model table's setters, and the last typed inserts and
erases.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `compstore-2026-12-02`).

## Summary

- Traced: **the hash index** a keyed table keeps by object (+0x34) and,
  when its flag bit 1 is set, by second key (+0x50).
  - Open addressing with linear probing: the first slot is
    (key × multiplier at +0xC) mod the bucket count (+0x8); an empty slot
    holds −1 (`CompHashIndex_Place` 0x823D9608).
  - The bucket count is **4/3** of the capacity (the constant 1.3333334 at
    0x820AD158), set when the index is rebuilt (`CompHashIndex_Rebuild`
    0x823D98B0).
  - Erasing a slot re-places every entry in the run after it, so there are
    no tombstones (`CompHashIndex_EraseSlot` 0x823D9668). Removing an
    entry moves the last entry into its place (`CompHashIndex_RemoveEntry`
    0x823D9840).
- Traced: **paged records.** A keyed table keeps its records in pages
  (page size +0x20, shift +0x26). Growing (`CompStore_GrowKeyed`
  0x823D9C58) makes a bigger page list, asks the table's +0x50 method for
  new pages, grows the extra-word array when flag bit 0 is set, and
  rebuilds both indexes. The typed record store at +0x18 that the typed
  inserts use works the same way, keyed by object id with its own
  multiplier (+0x14) (`CompRecStore_Insert` 0x823DB988,
  `CompRecStore_Grow` 0x823DB558).
- Traced: **look-up with the template.** `CompStore_FindWithTemplate`
  0x823DA720: when the object has no record and the table's flag bit 3 is
  clear, it asks 0x823F7B88 for another id of the object and looks again.
  This is the template fallback of the tables' `Get`
  ([components.md](components.md)).
- Traced: **iterators.** Slot 0 of every keyed table's virtual table
  (`CompTableKeyed_NewIterator` 0x823D9178) makes a 0x24-byte iterator over
  one object's records. Walks borrow one of **32** pooled buffers, each two
  2 KB arrays of 256 entries (`CompIterPool_Init` 0x823DAA40, pool from
  0x836587BC), and give it back to a lock-free free list (head 0x82F14EC0)
  with `CompIter_Release` 0x823DA9B0.
- Traced: **the registry lists.** Keyed tables are listed at 0x82F152C8
  (count 0x8313447C), named tables at 0x82F14EC8 (count 0x83134480).
  - `CompRegistry_HashTableNames` 0x823DBCA0 stores the hash of each
    table's name at +0x10; `CompRegistry_FindTable` 0x823DBF40 finds a
    table by that hash.
  - `CompRegistry_AssignIndices` 0x823DBDC8 gives the component-mask
    index (+0x4) to named tables that have none yet: first those with flag
    0x10, then those with 0x20, then those with 0x40 and neither of the
    others. It counts the 0x10 and 0x20 tables (0x83134488, 0x8313448C).
    Open: what the three flags mean.
- Traced: **the object model table** (keyed table 0x83658140, +0x30 model
  instance, +0x34 render instance): `ObjModel_SetModelInstance`
  0x823DB238, `ObjModel_ClearModelInstance` 0x823DB2B0,
  `ObjModel_GetModelInstance` 0x823DB1F0, `ObjModel_SetRenderInstance`
  0x823DB060 and `ObjModel_ClearRenderInstance` 0x823DB0D8. A set copies
  the object's current record (transform, the flag bits 0x8000, 0x4000
  and 0x2000, and +0x22 to +0x34) when there is one, changes the one
  field, and stores it back. A clear does nothing when the object has no
  record. The table's three listener calls are
  `CompTableKeyed_83658140_OnAdded` 0x823D8860, `_OnReplaced` 0x823D8800
  and `_OnRemoved` 0x823D87A0.
- Traced: **the last typed inserts and erases** (as on
  [component-table-inserts.md](component-table-inserts.md)), named by the
  table method that calls them. Several also have a direct gameplay
  caller: `Alarm_Activate` (`RtAlarm`), `FactionZone_OnActivate` and
  `_OnDeactivate` (`RtFactionZone`), `Ribbon_Activate` and `_Deactivate`,
  `SpeedLimit_Activate` and `_Deactivate`, `GenericLOD_Create` and
  `_Destroy`, `Template_Spawn` (`RtDebris`), `WeaponTrigger_Activate` and
  `Thrown_InitWeapon` (`RuntimeWeapon`), `RagdollComp_Dtor`
  (`RagdollController`).
- The port: `m2-assets` reads the tables into its own maps and needs none
  of this layout. Nothing in it depends on the hash or paging details.

## The port today

| What | 360 | Rust |
|---|---|---|
| Record look-up without a record of its own | falls back to the template's id unless the table's flag bit 3 is set | not checked |
| Component-mask indices | flag 0x10 tables first, then 0x20, then 0x40 | not modelled |

## Port checklist

1. Keep the template fallback per table: a table with flag bit 3 set
   must not fall back to the template's record.
2. Activation of alarms, faction zones, ribbons and speed limits adds a
   run-time record; deactivation removes it. Model these as run-time
   components, not as data loaded once.

## Measurement

Coverage: 61 functions newly cited (all named, tag `compstore-2026-12-02`):
8,852 to 8,913 of 38,832 functions (22.80% to 22.95%). Every function of
0x823D8000-0x823DFFFF is now cited.

## Still open

- Flags 0x10, 0x20 and 0x40 of a named table.
- `CompTableKeyed_GetField10` 0x823D90F8 and `CompTableKeyed_SetField0C`
  0x823D9100: shared keyed-table methods that read +0x10 and write +0xC.
- The second record copy (`ObjModelRec_CopyAlt` 0x823DB150) copies the
  transform with 0x82856358 instead of `Xform_Copy`; why both exist.

## Every function (address and name)

0x823D8060 `CompTable_RtAlarm_Insert`, 0x823D80C8 `CompTable_RtAlarm_Erase`, 0x823D8130 `CompTable_Usable_Insert`, 0x823D8198 `CompTable_RuntimeSeatPlayerUsable_Erase`, 0x823D8200 `CompTable_RagdollController_Insert`, 0x823D8268 `CompTable_RagdollController_Erase`, 0x823D82D0 `CompTable_RtFactionZone_Insert`, 0x823D8338 `CompTable_RtFactionZone_Erase`, 0x823D83A0 `CompTable_RtRibbon_Insert`, 0x823D8408 `CompTable_RtRibbon_Erase`, 0x823D8470 `CompTable_RtSpeedLimit_Insert`, 0x823D84D8 `CompTable_RtSpeedLimit_Erase`, 0x823D8540 `CompTable_RtTerrainChildren_Insert`, 0x823D85A8 `CompTable_RtTerrainChildren_Erase`, 0x823D8610 `CompTable_RtGenericLOD_Insert`, 0x823D8678 `CompTable_RtGenericLOD_Erase`, 0x823D86E0 `CompTable_RtGenericLODProxy_Erase`, 0x823D87A0 `CompTableKeyed_83658140_OnRemoved`, 0x823D8800 `CompTableKeyed_83658140_OnReplaced`, 0x823D8860 `CompTableKeyed_83658140_OnAdded`, 0x823D8A68 `CompTable_RtDebris_Insert`, 0x823D8D10 `CompTable_RuntimeWeapon_Insert`, 0x823D90F8 `CompTableKeyed_GetField10`, 0x823D9100 `CompTableKeyed_SetField0C`, 0x823D9178 `CompTableKeyed_NewIterator`, 0x823D91F8 `CompIter_DtorBase`, 0x823D9240 `CompIter_Dtor`, 0x823D93B8 `CompTable_HomingWeapon_Insert`, 0x823D9568 `CompTableBase_Dtor`, 0x823D95B0 `CompHashIndex_Free`, 0x823D9608 `CompHashIndex_Place`, 0x823D9668 `CompHashIndex_EraseSlot`, 0x823D97D0 `CompHashIndex_FindEntry`, 0x823D9840 `CompHashIndex_RemoveEntry`, 0x823D98B0 `CompHashIndex_Rebuild`, 0x823D9A50 `CompHashIndex_Clear`, 0x823D9BA0 `CompStore_DtorKeyed`, 0x823D9C58 `CompStore_GrowKeyed`, 0x823DA258 `CompStore_RemoveByKey`, 0x823DA720 `CompStore_FindWithTemplate`, 0x823DA838 `CompStore_Clear`, 0x823DA9B0 `CompIter_Release`, 0x823DAA40 `CompIterPool_Init`, 0x823DAFC0 `ObjModelRec_Copy`, 0x823DB060 `ObjModel_SetRenderInstance`, 0x823DB0D8 `ObjModel_ClearRenderInstance`, 0x823DB150 `ObjModelRec_CopyAlt`, 0x823DB1F0 `ObjModel_GetModelInstance`, 0x823DB238 `ObjModel_SetModelInstance`, 0x823DB2B0 `ObjModel_ClearModelInstance`, 0x823DB328 `CompRecStore_DtorBase`, 0x823DB370 `CompRecStore_FindSlot`, 0x823DB3E0 `CompRecStore_EraseSlot`, 0x823DB4B0 `CompRecStore_Place`, 0x823DB558 `CompRecStore_Grow`, 0x823DB988 `CompRecStore_Insert`, 0x823DBB30 `CompRecStore_Erase`, 0x823DBB98 `CompRecStore_Free`, 0x823DBCA0 `CompRegistry_HashTableNames`, 0x823DBDC8 `CompRegistry_AssignIndices`, 0x823DBF40 `CompRegistry_FindTable`.
