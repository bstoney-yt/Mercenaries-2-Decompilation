# The debris pools' weight, slot overrides and small sets

This page covers the uncited functions of 0x82240000-0x82247FFF of the
Xbox 360 program. It finishes the debris pools' slot list of
[spawn-list-streaming.md](spawn-list-streaming.md) (the weight and the
clear), and covers:

- an eight-slot override record;
- a spawner stop;
- the hash sets and maps the nearby code uses.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `dpool2-2026-12-02`). The pools themselves are in
[debris.md](debris.md).

## Summary

- Traced: **a debris slot's weight** (`DebrisPool_Weight` 0x82247080).
  From two inputs, a and b:

  `weight = clamp01(0.5 × (1 − clamp01(0.2 × b)) + 0.5 × a)`

  - A negative b counts as 5, so its half is 0.
  - Inferred: b is the age in seconds (the half fades out over 5 s),
    and a is a 0..1 importance.
  - The pools dispose of the lowest weight first
    (`DebrisPool_SortByWeight`).
- Traced: `DebrisPool_Resort` 0x822474D8 sorts the used slots by weight
  and relinks them in that order. `DebrisPool_ForgetObject` 0x82246B90
  sets an object's slots to weight 0 and marks them done without
  disposing of them. `DebrisPool_Clear` 0x82247FE0 disposes of every
  slot not yet done and rebuilds the free list of **80**.
- Traced: **slot overrides** (`SlotOverrides_Merge` 0x82242558,
  `SlotOverrides_Apply` 0x82243110). A record holds up to 8 slots of
  five optional values, each with a mask bit:
  - a byte (applied to +0x89);
  - two bytes in hundredths (applied ×0.01 to +0x7C and +0x78);
  - two words (applied to +0x6C and +0x2C).

  Merging copies the set values of one record onto another. Applying
  writes them to an object whose slot index (+0x8B) is 0 to 7. Open:
  what the objects and slots are.
- Traced: `Spawner_StopAndQueue` 0x82245900 stops a spawner's owner
  (`Spawner_StopOwner`) and adds it to a list (0x82DB6730, a set of
  1,024) when it has records in table 0x836544AC or 0x83658040.
  `ObjList6730_Add` 0x82245E20 and `ObjList6730_RemoveAt` 0x82245ED0
  keep that list.
- The port: debris lifetimes are fixed per chunk ([debris.md](debris.md),
  "The port today"). It has no weight blend of age and importance.

## Helpers (recovered code)

- Open-addressed sets and maps: `HashSet1024_Insert` 0x82246278,
  `HashSet1024_Remove` 0x822464F8, `HashSet256_Remove` 0x822462D8,
  `Map6F91C_Remove` 0x82246158 (64), `Map7A848_Find` 0x82245FB0 and
  `Map7A848_Remove` 0x822463E8 (128), `Map128_FindAt208` 0x82245F48.
- `Players_CollectSlotRecords` 0x82246608 lists one 0x620-byte record
  per player slot (table 0x831345C8). `Xform_TransformPointOf`
  0x82246990 moves a point by an object's transform.
  `Link_RecordOf_5` 0x82245D88 is a keyed lookup.
- Table add and remove: `CompTableS_*`, `CompTableT_AddReplicated`.

## The port today

| What | 360 | Rust |
|---|---|---|
| Debris slot weight | 0.5 × (1 − age/5 s) + 0.5 × importance, clamped | fixed lifetime |

## Port checklist

1. Rank debris for disposal by `0.5 × (1 − clamp01(age / 5)) +
   0.5 × importance`, lowest first.

## Measurement

Coverage: 22 functions newly cited (all named, tag `dpool2-2026-12-02`):
7,962 to 7,984 of 38,832 functions (20.50% to 20.56%).

For the port: break a crate stack in a full pool and log which pieces go
first (360: the oldest, least important).

## Still open

- What a and b are for each caller of `DebrisPool_Weight`.
- The slot override record's owner.
