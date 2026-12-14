# Spawn list streaming, the debris pool's list and atmosphere regions

This page covers the uncited functions of 0x82248000-0x8224DFFF of the
Xbox 360 program:

- **spawn lists**: how a list of templates with weights is registered,
  counted and released, and how a long list keeps only **four** of its
  templates loaded, swapping them on a 10, 15 and 30 second rhythm;
- the slot list behind the **debris pools** of [debris.md](debris.md):
  the cap, the used and free lists and the disposal of one object;
- small helpers: the object key cache, the shared resource ready test
  and several sorts;
- the atmosphere manager's set-up and its region list
  ([atmosphere.md](atmosphere.md)).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `spawnstream-2026-12-02`). How a spawner picks from its
list is in [spawners.md](spawners.md); the shared resource levels are in
[streaming.md](streaming.md).

## Summary

- Traced: a **spawn list** is a weighted list of template ids
  (`WeightedList_Init` 0x82248E60). Each weight under 1 counts as 1 in
  the total, and the entries are sorted by weight. Lists are found by
  key through `Ai.GetSpawnList`'s lookup (0x82249360).
- Traced: an object's spawn list can be read from its components
  (`SpawnList_RegisterFromObject` 0x82249230): up to **64** entries,
  and at most **256** such lists in the game.
- Traced: each template in a list is reference counted
  (`SpawnTemplate_AddRef` 0x82249E08), with at most **128** templates
  counted at once. A list has two holders, script and the rest (+0x14,
  +0x18); when both reach 0 it lets go of its templates and is freed
  (`SpawnList_Release` 0x82249EE0).
- Traced: **streaming a list** (`SpawnStream_Start` 0x8224AD00):
  - a list of **fewer than 5** templates loads them all (mode 2);
  - a longer list (mode 1, `SpawnStream_StartRotating` 0x8224B428)
    always loads its **last** template, and three more, taking those
    already loaded first and counting down from the end.
- Traced: **the rotation** (`SpawnStream_Tick` 0x8224AF20). A clock
  goes up by the frame time, at most **0.2 s** a frame, and every
  **1 s** a counter goes up by one:

  | Count | Slot | Change |
  |---|---|---|
  | 10 | first | unload it, load the next template (wrapping to the first, never the last) |
  | 15 | second | unload it, load the one before (wrapping to the second to last) |
  | 30 | third | unload it, load one at random; the counter goes back to 0 |

  A slot never takes a template another slot holds. So the set of loaded
  templates changes every 10, 15 and 30 s, a 30 s cycle.
- Traced: a template's state is 0 (unloaded), 1 (asked for), 2 (loaded)
  or 3 (loaded but not asked for). Each tick moves 1 to 2 once all its
  assets are in (`SharedRes_AllLoaded` 0x8224A360: each found, of type 2
  or 4, and ready).
- Traced: a spawn **picks only among loaded templates**
  (`SpawnStream_PickLoaded` 0x8224ADD8, states 2 and 3), at random by
  weight (under 1 counts as 1), over at most 64 of them.
- Traced: the debris pools' slot list holds at most **80** slots of
  0x24 bytes (`DebrisPool_SetCap` 0x82248360). Lowering the cap disposes
  of the oldest used slots until the count fits.
- Traced: an atmosphere region added later (`AtmoRegions_Add`
  0x8224D4B8) follows the same rule as the start-up list: shape kind 2
  or 4, at most **64**, no repeats, on its `Default` setting
  (0xBA71C11C).
- The port: it picks a spawner's template from the whole list by weight
  (`population.rs`); every template is always available. It has no
  rotation and no template limit.

## Spawn lists (recovered code)

- `SpawnTemplate_Find` 0x82248DF8 looks a template up in a 150-slot
  hash map (0x8357B018) and returns its count record; it is 16 bytes:
  count, unused, template id and the template's object key
  (`ObjectKeyCache_Get` 0x8224A210).
- `SpawnList_CopyToStore` 0x82249628 empties store 0x836573D0 and puts
  an object's entries in it, weights under 2 written as 1.
- `SpawnListMap_Remove` 0x8224B688 (100 slots, 0x8357AC28) and
  `SpawnTemplateMap_Remove` 0x8224B7B0 (150 slots) remove a key from the
  open-addressed maps and move the entries after it back.
- `WeightedList_Delete` 0x822491D0 frees a list's two arrays.
- `SharedRes_Release` 0x8224A168 lowers a shared resource's count; at
  the last holder it releases its model (level 1) and each asset
  (level 3). Its acquire is 0x8224A0C8 ([streaming.md](streaming.md)).
- `SpawnStream_Load` 0x8224B2B8 and `SpawnStream_Unload` 0x8224B228
  acquire or release one template's shared resource and set its state.

## The object key cache (recovered code)

`ObjectKeyCache_Build` 0x8224A570 makes one 20-byte key
(`ObjectKey_Build` 0x8224A6A0) for each template of the store and maps
them in a 512-slot hash map (0x8357ED88). `ObjectKeyCache_Get` builds
the cache on first use and adds a missing id, up to **64** extra.
`ObjectKeyCache_Clear` 0x8224A470 frees both.

## The debris pools' slot list (recovered code)

A pool record keeps 80 slots of 0x24 bytes, a used list and a free list
(heads at +0xDC4 and +0xDC0, links from +0xC80 and +0xB40), the count
(+0xDC8), the cap (+0xDCC) and how many it has disposed of (+0xDF4).

- `DebrisPool_LinkFront` 0x822484B0, `DebrisPool_Unlink` 0x82248528,
  `DebrisPool_OldestUsed` 0x82248488 and `DebrisPool_FreeSlot`
  0x822483E8 keep the two lists.
- `DebrisPool_SortByWeight` 0x82248588 sorts slots by their weight
  (+0x14); `DebrisPool_RelinkInOrder` 0x822486F0 puts them back at the
  front of the used list in that order.
- `DebrisPool_DisposeOne` 0x82248208 disposes of a slot's object once:
  it either posts it to the removal queue (0x8357F9B8) or, for a
  hibernating object, ends its hibernation; then it counts it and marks
  the slot done. The network flag 0x82DE698F changes which test comes
  first (Open: the exact rule).

## Sorts (recovered code)

Quick sorts with an explicit stack: `SortInts_Quick` 0x8224BCA8,
`SortIntPairs_Quick` 0x8224B9D0 (by the second word, then the first),
`SortFloatKeyed_Quick` 0x822487E8 and `SortFloatKeyed_QuickB`
0x82248968 (float keys with a matching array; they finish with the
insertion sorts `SortFloatKeyed_Insert` 0x82248AE8 and
`SortFloatKeyed_InsertB` 0x82248C38). `SortInts_Unique` 0x8224B8D8
and `IntPairs_Unique` 0x8224BB80 drop repeats from sorted arrays.

## The atmosphere manager (recovered code)

- `AtmoMgr_StaticInit` 0x8224C1A0 sets up the manager at 0x8348AE38
  (blend 1, time 0) and empties its two 64-entry tables: the region ids
  (0x82F0D158) and their settings (0x82F0D058). `AtmoMgr_Dtor`
  0x8224C2C0 empties them again; `AtmoMgr_DeletingDtor` 0x8224C270 and
  `SystemBase_DeletingDtor` 0x8224BE60 free it (the second is the shared
  base of several systems, vtable 0x820D2414; renamed in round 32).
- `AtmoRecord_CopySettings` 0x8224D900 copies a record's fields
  (+0x10 to +0x190 and +0x23C to +0x2F0), leaving out +0x194 to +0x238.
  Inferred: those are the derived colours and ramps rebuilt at
  0x8224E500.
- `AtmoState_DeletingDtor` 0x8224D8A0 frees a 0xB88-byte object next
  to them (Inferred: atmosphere state, sets +0xB80 to -1).
- `Resource_IsReadyCached` 0x8224BDE8 asks a resource whether it is
  ready (virtual +0x24) and keeps a yes in bit 0 of +0x16.
- `Activator_Refresh` 0x8224BEA8 turns an object on (virtual +0x14)
  when it has a count of 1 or more and nothing blocks it (+0xC), off
  (virtual +0x18) otherwise, keeping the state in bit 0x40 of +4.

## The port today

| What | 360 | Rust |
|---|---|---|
| Templates of a list | 4 loaded at a time when the list has 5 or more | all always |
| Rotation | first slot every 10 s, second every 15 s, third every 30 s | none |
| Pick | weighted, among loaded templates only | weighted, over the whole list |
| Templates counted | 128 at most | no limit |
| Debris pool slots | 80 at most | invented total cap ([debris.md](debris.md)) |

## Port checklist

1. For spawn lists of 5 or more templates, keep four available: the
   last, plus three slots that start from the end.
2. Advance a 1 s counter by the frame time (at most 0.2 s a frame);
   move the first slot forward at 10, the second back at 15, the third
   to a random template at 30, then reset. No two slots hold the same
   template.
3. Pick a spawn's template by weight among the available ones only.
4. Cap a debris pool's slots at 80.

## Measurement

Coverage: 45 functions newly cited (all named, tag
`spawnstream-2026-12-02`): 7,629 to 7,674 of 38,832 functions (19.65%
to 19.76%).

For the port: over 60 s at one spawner with a list of 8 templates,
count the distinct templates spawned in each 10 s window (360: at most
4; port today: up to 8).

## Still open

- Which lists stream this way in shipped play, and who calls
  `SpawnStream_Start` (lists with 5 or more entries).
- What the object key built by `ObjectKey_Build` holds.
- Which object `Activator_Refresh` serves.
