# Level of detail: model LODs, stand-in objects, terrain, and what survives sleep

This page covers how the 360 program picks what detail to draw. It follows
[streaming.md](streaming.md), which maps what is *loaded*: the archives'
quality tiers Q3 to Q0, and the quality band that moves an object's model
to a finer tier as a player comes near. This page covers what is *drawn*
from what is loaded:

- which of a model's own LODs is drawn, and how it fades between two;
- `GenericLOD`: objects that put a different object in their place by
  distance;
- terrain: the per-patch fade and detail distances, and the low-resolution
  terrain that stands in for a patch that isn't there;
- what happens to an object's damage while it hibernates.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database (2026-12-02,
tag `lod-2026-12-02`).

## Summary

- A model has up to eight LODs. Each segment has a byte that says which
  LODs it belongs to. Each view draws the segments of one LOD:
  `L = floor(log2(d ÷ (D × s))) + 1`, kept between the finest LOD that has
  streamed in and the model's coarsest. `d` is the depth of the nearest
  corner of the model's box in the view, `D` is the model's LOD distance
  (its `INFO` +0x38; 30 m in the port's test model) and `s` is the view's LOD
  scale. So each LOD covers twice the distance of the one before: with
  `D` = 30 and `s` = 1, LOD 0 is drawn to 30 m, LOD 1 to 60 m, LOD 2 to
  120 m, and so on. **Traced.**
- `GenericLOD` swaps in another object. A placed object can carry up to four
  `{Start, End, Template}` bands. While a player's camera is between
  `Start` and `End`, an object is spawned from `Template` at its place;
  outside the band, that object is deleted. **Traced.**
- Terrain patches fade out between `Global Fade Start Distance` and
  `Global Fade End Distance` (100 and 150 m when an object has no
  `TerrainFade` record). Their detail texture fades between 15 and 20 m and
  tiles at 2. A low-resolution terrain tile is hidden while the full
  terrain object it stands in for exists, and shown again when that object
  is removed. **Traced.**
- An object's health is not touched by hibernation. Its `RuntimeHealth`
  record is not in any hibernation manager's list, so a damaged or
  destroyed object is still damaged or destroyed when it wakes. **Traced**
  (by what the registration list holds).

## Model LODs (recovered code)

### The model record

`Model_ReadInfo` (0x821C2B98) reads a model's 0x48-byte `INFO` block into
the loaded model. The layout matches what `m2-assets` `model.rs` already
parses from samples:

| `INFO` | Loaded model | Meaning |
|---|---|---|
| +0x04..+0x18 | +0x1C..+0x30 | bounding box |
| +0x1C | +0x18 | flags |
| +0x20 | +0x5C | node count (nodes are 0xB0 bytes) |
| +0x28 | +0x4C | segment count (segments are 4 bytes: node, geometry slot, LOD byte) |
| +0x2C | +0x54 | geometry slot count |
| +0x34 | +0x7C | **LOD count** |
| +0x38 | +0x84 | **LOD distance `D`** (port: `lod_distance`) |
| +0x3C | +0x88 | crossfade scale (always 5.0 in samples) |
| +0x40..+0x47 | +0x8C | four 16-bit LOD masks, one per quality tier |

So `model.rs`'s "probably a draw or LOD distance" at 0x38 is the LOD
distance. Its two "LOD mask" fields at 0x44 and 0x46 are the last two of
four masks (0x40 to 0x46).

**The finest LOD allowed** (loaded model +0x80) is set when the model's
streamed tier changes (0x821C1DF0 and 0x821C1E50). It becomes the lowest
bit set in that tier's mask. A model whose fine geometry hasn't streamed in
can't pick a LOD that needs it. **Traced.**

### Choosing the LOD (`ModelRenderable_ChooseLod`, 0x821C7D68)

Once per view, and again whenever the view's LOD scale changes:

1. **Depth.** `Model_NearestBoxDepth` (0x821C7878) puts the eight corners
   of the model's box through the view and takes the smallest depth (kept
   under 65,535). A renderable flagged 0x2000 uses the straight-line
   distance from the camera to its own origin instead.
2. **Level.** `Model_LodForDistance` (0x821C2048) computes
   `r = d ÷ (D × s)`, raises `r` to at least 0.2, and takes
   `L = floor(log2 r) + 1` (read from the float's exponent). It then keeps
   `L` between the finest allowed (+0x80) and LOD count − 1. When `L` is
   not the finest allowed, the fraction `r − 2^(L−1)` is kept for the
   crossfade.
3. **Masks.** The segments to draw are those whose LOD byte has bit `L`.
   A renderable flagged 0x200 also draws `L − 1` (when that is still
   allowed) and `L + 1`, for the crossfade.

`s` is a float in the view record (stride 0xE80, at 0x8365F980). What sets
it is **Open**. `Graphics.Camera.SetLodParams` (0x82318828) writes two
floats into the current camera entry, not into this field.

### Drawing (`ModelRenderable_Render`, 0x821C4498)

A segment is drawn when all of these hold:

- its geometry slot is loaded;
- its LOD byte meets the view's mask;
- its node isn't hidden;
- the view's fade (+0x2E4, from 0x821C7F88) is at least 0.0001.

When the crossfade factor (+0x2D8 × the model's +0x88) is strictly between
0 and 1, or either fade value (the view's, or the model's own opacity
+0x19C) is under 1, the segment is drawn twice, with two sort numbers one
after the other. There is no dither (corrected 2026-12-31: this page took
the sort numbers for dither keys). `Prim_Add` 0x8256AF40 puts both in phase
5, which turns alpha blending on (0x8256CAE0), and `Prim_SubmitToGpu`
0x8256BBA8 draws the first with colour writes off and the second with depth
writes off. So the model's **depth is laid first, then its colour is
blended over what is behind it** by the segment's alpha: only its nearest
surface shows, not its inside. **Traced**. At opacity 0 it is not drawn.
The two sort numbers are one pair a model: all its segments' depth, then all
their colour. The key (`Prim_AssignKeys` 0x8256B168) goes by phase, then in
phase 5 by a depth given once a model, the farthest first, then by sort
number. So the model takes its turn among everything see-through by its own
distance, and hides only what is drawn after it; the water
(`WaterRender_DrawSurface` 0x821D7078, phase 2) is drawn before all of them.
The renderable's two other draw slots (0x821C4F30, 0x821C50C0) read the
view's fade but not +0x19C.

## `GenericLOD`: a stand-in object by distance

The record (version 0x53, 53 records in `vz.wad`; [components.md](components.md))
has four fields: `LOD`, `Start`, `End` and `Template`.

- **Create** (`GenericLOD_Create`, 0x82405230, when the object is set up).
  The object's records are gathered into one runtime record of up to four
  bands. Each band keeps `Start²`, `End²`, the template and the spawned
  object (none yet). **Traced.**
- **Each frame** (`GenericLOD_Update` 0x821DF2C8, run by the frame's
  component pass 0x8240ADF8). This only runs while the world is running
  (byte +0x63 of the settings at 0x83134130). For each player view (views 1
  and up), for each band:
  - camera within `[Start, End)`, with no object spawned yet: spawn one from
    `Template` at the owner's transform (when an object slot is free), and
    remember it;
  - within the band with an object already spawned: move it to the owner's
    transform;
  - outside the band: delete the spawned object (through the removal queue
    0x8357F9B8) and forget it. **Traced.**
- **Destroy** (`GenericLOD_Destroy` 0x824053B0) deletes any spawned
  objects. **Traced.**

So far objects can be swapped for simpler stand-ins (or the other way
round) by placing bands with matching ends. What the 53 records place is
**From samples** to be read; the port has none of this.

## Terrain

### Patches and fade (`TerrainObject_Create`, 0x82402200)

A `TerrainObject` (its `TerrainMesh` asset, type 0x7C569307) makes one
renderable per patch of the mesh (count at asset +0x24, 0x3C bytes each).
Each patch requests its own geometry at level 3 (`TerrainMeshRenderable_Init`
0x821F4F08). The five `TerrainFade` values come from the object's record,
or from defaults when it has none. **Traced:**

| Field | Default | Kept as |
|---|---|---|
| `Global Fade Start Distance` | 100 | start, and 1 / (end − start) |
| `Global Fade End Distance` | 150 | |
| `Detail Fade Start Distance` | 15 | start, and 1 / (end − start) |
| `Detail Fade End Distance` | 20 | |
| `Detail Tiling Distance` | 2 | 1 / tiling |

They reach the terrain shaders as `FadeDistances` (0x821F4540). The four
`TerrainFade` records in `vz.wad` override these per object. **Read from
the data (2026-12-17):** they are all template records. Three hold 200,
400, 15, 20 and 2. The fourth, template 0x80006911, holds -75, 300, 15,
20 and 2, and it is the template of all 400 `TerrainObject`s. So on the
island a cell's colour map is already a fifth of the ground's colour at
the camera and all of it at 300 m, and its detail grain fades between 15
and 20 m and repeats every 2 m. The terrain vertex shader (shader bank
entry 521, `FadeDistances` at c240-c241) makes the colour map's share
max(1 - the vertex colour's layer weights, (d - global start) / (end -
start)), the grain's 1 - (d - detail start) / (end - start), both
clamped, with d the 3D distance to the camera, and the grain's
coordinates world x and z over the tiling. The port's ground shader has
that shape. It also makes the terrain's physics actor
and its bounds record.

### Low-resolution terrain

A `LowResTerrainObject` (401 records) has two fields:
`LowResTerrainAsset` (type `LowResTerrain`, 0x1602815C) and
`HighResTerrainPatchObjectID`. The first time it's needed,
`LowResTerrain_BuildPatchMap` (0x821F3050) maps every high-resolution
terrain object to its low-resolution object
(`TerrainGuidMappingHighResToLowRes`, store 0x836581BC). **Traced:**

- `TerrainObject_Create` hides the matching low-resolution tile
  (`TerrainObject_SetLowResHidden` 0x82402068 sets bit 0 of its
  renderable's flags).
- `TerrainObject_Destroy` (0x824026E8) shows it again.

Each `LowResTerrainObject` makes one renderable over its whole tile
(`LowResTerrainRenderable_Init` 0x821F3258) and its own physics actor
(`LowResTerrainObject_Create` 0x82402B10; released by 0x82402C68).

So which terrain is drawn follows which `TerrainObject`s exist, and that
follows hibernation (their `HibernationControl` distance). It does not
follow a draw distance.

## Damage across hibernation

- `Object_IsAlive` (0x823F8038): with a `RuntimeHealth` record (store
  0x83656558, health at +4) the object is alive at 0.01 or more. With none,
  it is alive when its template's `Health` is 0.01 or more (or it has no
  `Health`) and it isn't flagged dead (bit 0x80 of +0x1A in its 0x8365808C
  record). **Traced.**
- `Hib_HibernateObject` (see [hibernation.md](hibernation.md)) removes an
  object's records only from the tables registered with
  `Hib_RegisterComponentManager`. All of them are registered by one
  function, 0x82405920, which makes about 100 calls. That function names
  the `GenericLOD`, `LowResTerrainObject` and `RtGenericLOD` stores. It
  never names the `RuntimeHealth` store (0x83656540; its 72 code
  references were all listed). So hibernation keeps the health and the
  dead flag, and a burnt-out wreck or a felled building is still that way
  when the player returns. **Traced** (by what is and isn't registered).
- Objects only leave memory when their layer is unloaded or the object is
  removed. Layers are held at Q3 for the session ([streaming.md](streaming.md)).

## The port today

| What | 360 | Port |
|---|---|---|
| Model LOD | per view by depth, `D` × 2^n bands, crossfade | always the finest LOD that has geometry (`has_lod` search from 0 in `model.rs`, `vehicle.rs`, `physics.rs`) |
| Draw distance of objects | none by size; LOD, frustum and fade | 2,000 m for objects, 80 × size up to 800 m for props (invented, `stream.rs`) |
| `GenericLOD` stand-ins | spawn and delete by band | none |
| Full terrain vs low-res | full terrain where its `TerrainObject` exists (hibernation), low-res elsewhere | full terrain within 1,000 m (invented `detail_radius`), low-res elsewhere |
| Terrain fade | each object's `TerrainFade` (the cells': -75 → 300 m, detail 15 → 20 m, tiling 2), else 100 → 150, 15 → 20, 2 | cells: their object's `TerrainFade` (`m2-engine` `world::TerrainFade`, `terrain_fades`, `WorldIndex::cell_fades`; 2026-12-17). Low-resolution tiles keep the guesses in `m2-render` `gpu/mod.rs` and a 6 m tiling |
| Damage while asleep | kept | the port keeps its own records; no hibernation removal to check |

## Port checklist

1. `m2-assets`: name `INFO` +0x38 as the LOD distance, +0x3C as the
   crossfade scale, and +0x40..+0x47 as four tier masks (rename the two
   existing fields).
2. Pick each model's LOD per frame: `L = floor(log2(max(d ÷ (D × s), 0.2)))
   + 1`, kept between the finest loaded tier's lowest mask bit and
   `count − 1`, with `d` the nearest box-corner depth and `s` = 1 until its
   writer is found (invented). Draw segments whose LOD byte has bit `L`.
3. Crossfade (flag 0x200): also draw `L ± 1`, the two blended by the
   fraction `r − 2^(L−1)`, each with its depth laid first (`m2-render`
   draws a solid with a `DrawCall::tint` alpha under 1 so).
4. Drop the invented object draw distances (2,000 m and 80 × size) once
   LODs and hibernation decide what is drawn. Keep a generous cap only as a
   PC performance setting, listed in GAPS.md.
5. `GenericLOD`: read the 53 records, build up to four bands per object,
   and spawn and delete the stand-ins by camera distance each frame.
6. Terrain: replace `detail_radius` with "full terrain where its
   `TerrainObject` is awake, low-res where not", using the
   `HighResTerrainPatchObjectID` map.
7. ~~Terrain fade: read `TerrainFade` (defaults 100/150, 15/20, 2) and use
   them for the patch fade and the detail fade and tiling, in place of the
   guesses in `gpu/mod.rs`.~~ Done for cells (2026-12-17). Open: what the
   low-resolution tiles' shader fades by.
8. Keep health and the dead flag through hibernation and object
   re-streaming (a test that damages, hibernates, wakes and checks it).

## Measurement

Before: the port draws LOD 0 of a 30 m-`D` model at every distance. After
item 2, the same model at 50 m draws LOD 1, at 100 m LOD 2, and at 25 m
LOD 0 (with `s` = 1). A unit test can pin `Model_LodForDistance` for these
distances and for the clamps (finest allowed 1 → never LOD 0; three LODs →
never above 2).

## Function index

| Address | Name | Role |
|---|---|---|
| 0x821C2B98 | `Model_ReadInfo` | Reads `INFO` into the loaded model |
| 0x821C1DF0, 0x821C1E50 | (tier → finest LOD) | Lowest bit of the tier's mask |
| 0x821C2048 | `Model_LodForDistance` | `floor(log2 r) + 1`, clamped |
| 0x821C7878 | `Model_NearestBoxDepth` | Nearest box corner's depth |
| 0x821C7D68 | `ModelRenderable_ChooseLod` | Per-view LOD and masks |
| 0x821C7F88 | `ModelRenderable_ViewFade` | Per-view fade value and clip records |
| 0x821C3B08 | `ModelRenderable_Create` | Model renderable (vtable 0x820CA2A0) |
| 0x821C4498 | `ModelRenderable_Render` | Draws the segments of the view's LOD |
| 0x82405230 | `GenericLOD_Create` | Up to four bands |
| 0x821DF2C8 | `GenericLOD_Update` | Spawn, move or delete per band |
| 0x824053B0 | `GenericLOD_Destroy` | Deletes spawned stand-ins |
| 0x8240ADF8 | `RtComponents_FrameStep` | The frame's component pass |
| 0x82402200 | `TerrainObject_Create` | Patches, fade, physics, hides low-res |
| 0x824026E8 | `TerrainObject_Destroy` | Shows low-res again |
| 0x82402068 | `TerrainObject_SetLowResHidden` | Bit 0 of the low-res renderable |
| 0x821F4F08 | `TerrainMeshRenderable_Init` | Patch renderable, fade values |
| 0x821F3050 | `LowResTerrain_BuildPatchMap` | High-res → low-res map |
| 0x821F3258 | `LowResTerrainRenderable_Init` | Low-res tile renderable |
| 0x82402B10 | `LowResTerrainObject_Create` | Renderable and physics |
| 0x82402C68 | `LowResTerrainObject_Destroy` | Releases them |
| 0x823F8038 | `Object_IsAlive` | Runtime health, template health, dead flag |
| 0x82318828 | `lua_Graphics_Camera_SetLodParams` | Two floats into the camera entry |

## Still open

- What writes the view's LOD scale `s`, and what reads the two
  `SetLodParams` floats.
- What the 53 `GenericLOD` and 4 `TerrainFade` records hold (a data read).
- What 0x821C4F30 (the renderable's fourth slot, drawing by mask +0x2CC)
  is for; it looks like the shadow or depth pass.
