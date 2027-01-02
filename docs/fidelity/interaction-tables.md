# Interaction tables, per-part keys and the main loop

This page covers 0x82398000-0x8239A5D8 of the Xbox 360 program:

- the six **interaction tables**: two-key lookups for damage, particles,
  sounds and decals;
- how a hit finds the struck part's **keys** (`ModifierKey`,
  `ParticleKey`, `SoundKey`) and the round's `DamageKey`;
- the game's **main function** and its frame.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `itab-2026-12-02`).

Most of the tables are already in the port (`m2-engine` `tuning.rs`
`DamageTable` and `KeyTable`). This page records the shared code and
what the port does not yet read.

## The six tables (recovered code)

One asset type holds a table of the kind its `INFO` chunk names
(0x821AF2F0). The tables live at 0x82DE49B0 + 0x24 x (kind - 1):

| Kind | What | Cell | Parse | Lookup | Used by |
|---|---|---|---|---|---|
| 1 | damage: `ModifierKey` row x `DamageKey` column | a float | `InteractionTbl1_Parse` 0x82399230 | `DamageTable_Lookup` 0x823987D0 | hits, area damage, crashes, debris, AI (0x822EEDC0, 0x822EF4C0, 0x822EFE48) |
| 2 | particles (`ParticleKey`) | two words | `InteractionTbl2_Parse` 0x823993F8 | `Interaction_Lookup2` 0x82398890 | impact effects, water splashes, ground marks, 0x8217D0A8, 0x8218B410 |
| 3 | sounds (`SoundKey`) | two words | `InteractionTbl3_Parse` 0x823995D0 | `Interaction_Lookup3` 0x82398958 | 0x8235E850 (both key orders) |
| 4 | unknown | two floats | `InteractionTbl4_Parse` 0x823997A8 | none in this block | Open |
| 5, 6 | decals (flag picks 5 or 6) | five words | `Interaction_ParseDecal` 0x823999A0 | `Interaction_LookupDecal` 0x82398A20 | decal projector, debris |

Traced, for every kind:

- The asset holds the row count, the column count, the row keys, the
  column keys, then rows x columns cells, row by row.
- A lookup finds the row of the first key and the column of the second.
  **A key the table lacks falls back to index 0** (the first row or
  column), so an unknown key still gets a cell. The port's
  `DamageTable::cell` and `KeyTable` already do this.
- `Interaction_ClearAll` 0x823986D0 frees all six.

The decal cell's five words are: the decal-table key, two per-hit effect
words, and (word 4) the template the debris manager uses for impact
debris ([debris.md](debris.md)). Word 4 being a template name is Traced
from the debris manager; what it means for the decal projector is Open.

## Keys of a struck part (recovered code)

- `Object_ModifierKeyAt` 0x82398D48 gives the struck part's
  `ModifierKey`. `PartMap_Build` 0x82398BF8 collects the object's
  per-node `ModifierKey` entries (component 0x83654964), and
  `PartMap_FindUp` 0x82398B18 walks up the node hierarchy from the hit
  node until it finds a node with one. With none on the way, the whole
  object's entry is used.
- `Object_ParticleKeyAt` 0x82398EA0 does the same for `ParticleKey`
  (0x836549E0). `Object_ParticleKeyOfHit` 0x82398E18 first lets a shape
  of kind 13 give its own key.
- `SoundKey` (0x83654A5C) is read the same way by 0x82399040.
- `Object_DamageKey` 0x82398FC0 gives an object's `DamageKey`
  (0x83654BA0's store). With none it gives **0xED057225**. The port's
  `surface.rs` meets the same word as the unnamed surface of the town
  batches (Inferred: one default key name used in both places).

## The main function (recovered code)

`Game_Main` 0x823984C0:

1. splits the command line: the first quoted part goes to 0x82F14AB8,
   the rest to 0x82F146B8;
2. reads `first.ini` and `multiplayer.ini` (see
   [game-flow.md](game-flow.md)) and registers the asset types;
3. runs `Game_Frame` 0x82398358 forever.

`Game_Frame`:

1. on the first frame, starts the flow (0x82216860) and sets the main
   object's +0x3C to 1;
2. steps the clock (`Frame_UpdateClock`) with **the previous frame's
   measured time** (0x8313446C);
3. runs the frame (0x82217B10), inside a profiling bracket when the
   main object's top flag is set;
4. measures this frame with the time base and stores it in 0x8313446C
   for the next one.

So the game's frame time is the last frame's wall time. Any clamp lies in
`Frame_UpdateClock` (Open on this page). The physics step's own 1-3
substeps are in [physics-frame.md](physics-frame.md).

`ProfileFile_NextName` 0x82398188 steps a 0..5 index to the next one in
use and writes that name plus `.pws` (Inferred: the profile file names).

## The port today

| What | 360 | Rust (`m2-engine` `tuning.rs`) |
|---|---|---|
| Damage, particle and sound tables | kinds 1-3 | read (`DamageTable`, `KeyTable`) |
| Missing key | index 0 | index 0 |
| Kind 4 | two floats per cell | not read |
| Decal tables (5, 6) | five words per cell | the first word read (`decals.rs`); the effect and debris words not |
| Key of a struck part | nearest node up the hierarchy with one | ported for `ModifierKey` (weapons.md) |
| Missing `DamageKey` | 0xED057225 | 0 (`durability.rs`) |

## Port checklist

1. Read the decal tables' debris words (kinds 5 and 6) so impact debris
   can find its templates.
2. Use 0xED057225 as the `DamageKey` of an object without one.
3. Walk up the nodes for `ParticleKey` and `SoundKey` as for
   `ModifierKey`.

## Measurement

Coverage: 44 functions named (tag `itab-2026-12-02`); with the two
decal-table functions named before, 36 are new: 6,272 to 6,308 of
38,832 functions (16.15% to 16.24%).

For the port: list every asset of the table type in vz.wad with its kind,
row count and column count, and check that kinds 4-6 are found.

## Still open

- What table kind 4 holds and which code reads it.
- Which text hashes to 0xED057225.
- Whether `Frame_UpdateClock` clamps the frame time.
- The rest of the block from 0x8239A5D8 is the save-slot manager (50
  slots); it is the next round.
