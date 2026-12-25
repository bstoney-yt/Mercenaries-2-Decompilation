# Ground drawn with wrong or no textures (T1, R2)

Two reports, two faults found and corrected in `crates/m2-engine/src/stream.rs`.
**Neither is shown to be what was seen**, so both reports stay open until a
play test. Both faults are in our caches, not behaviour of the 360.

## T1: mountains draw with the wrong textures (#1645)

Unknown pending investigation · P2. Reported from the 2026-12-17 playtest,
with no place or recording time.

1. **Original**: each cell material names a terrain shader, a colour map, a
   detail map and up to four layers, each with its own UV matrix (recovered
   data, `crates/m2-assets/src/terrain.rs`). The 360's terrain vertex shader
   has been read for its fades ([lod.md](../lod.md)); which space the layer
   matrices apply to, and their layout, are not traced (Unknown).
2. **Ours, before**: `World` kept each ground material's id by its textures.
   Dropping the last cell using one freed the id (`MaterialCache::release`,
   `model.rs`) but left the entry, and the next material defined took the id.
   The ground loaded again then drew with whatever held it (another cell's
   ground, or a model's material) without holding its own textures.
3. **Difference**: ground, hills included, draws with another material after
   its cell is dropped and loaded again, white if that material is white or
   untextured. It does not reach road or pavement pieces.
4. **Likely cause**: the fault above fits the report but is not shown to be it.
5. **Evidence available**: the game's terrain cells and tiles, the 360's
   terrain shaders, a playtest recording.
6. **Correction**: `release_held` drops freed ids from the cache.
7. **Verification**: `a_freed_ground_material_is_not_reused_for_its_old_ground`.
   Play: look at mountains near and far, leave far enough for their cells to
   drop, and come back.
8. **Risk**: low. Only entries for freed ids are dropped.

Other candidates, none shown to happen with the game's data:

- `cell_surface` (`world.rs`) leaves out a layer slot with no texture, which
  would move later layers onto the wrong vertex-colour weights.
- The layer matrices are documented as from cell space
  (`crates/m2-assets/src/terrain.rs`) but are applied to the world position
  (`crates/m2-render/src/gpu/shader.rs`, `layer_uv`).
- A low-resolution tile (`world.rs`) draws every range with its first
  material's colour map. Wrong only if a tile's materials have other maps.
- `ground_material` (`stream.rs`) stops at the first layer that could not be
  read, and the cell stays so until it is loaded again.

For a patch that still looks wrong, note its position and run with
`M2_LOG_TERRAIN=<cell hashes>` and `M2_TERRAIN_NEAR=x,z,r`, and with
`M2_GROUND=map` and `=nolayers` to tell the colour map from the layers.

## R2: plain white-grey streets and ground

Unknown pending investigation · P1. Seen in play on 2026-12-24 (native Linux
build 7e3e0886): a city street and its pavements by the UP HQ, the ground
under its gate and nearby hills drew white-grey with no texture, from a
straight edge, while buildings, trees and grass looked normal.

1. **Original**: a resource is let go only when no request holds it
   (`ResMgr_Release` 0x82846D48, [streaming.md](../streaming.md)), so ground
   still to be shown keeps its textures (inferred).
2. **Ours, before**: the loader sends each texture once and only the world's
   own frees were passed back to it. Props free through the same
   `MaterialCache` without telling it (`free_far_models`,
   `crates/m2-alpha/src/props.rs`). Models asked for a missing texture again;
   terrain and scatter did not, so a road or pavement piece was put up plain
   grey (0.6, `material_biased`, `model.rs`).
3. **Difference**: grey roads and pavements until their cells drop. Ground
   without its colour map draws olive (0.32, 0.42, 0.22), not white, so this
   fault does not explain white hills unless what was seen there was road or
   pavement pieces. The T1 fault can reach hills.
4. **Likely cause**: not known for what was seen. The session log of that play
   has props freeing 1646 textures when the player was moved away for a
   briefing; it does not say which.
5. **Evidence available**: that session log (not committed), synthetic tests.
6. **Correction**: terrain and scatter check their textures as they arrive and
   ask for the load again (`read_again_if_freed`, `stream.rs`).
7. **Verification**:
   `a_cell_waits_for_a_texture_freed_since_the_loader_sent_it`,
   `only_wanted_ground_is_read_again_for_a_freed_texture` and
   `scatter_waits_for_a_texture_freed_since_the_loader_sent_it`. Play: drive
   round the UP HQ, far out and back, before and after a briefing. Keep the
   log. The lines to look for:
   - `stream: ... were freed since they were sent; reading it again`
   - `terrain <cell> at [x, z]: piece <i> (...) draws without textures [...]`
   - `... (ground) draws with material <n>, which holds [...] and not its
     textures [...]` (the T1 fault; it misses an id taken by a material
     holding the same textures; checked by
     `ground_drawing_another_materials_textures_is_named`)

   With none of them, run with `M2_LOG_TERRAIN=<cell>`.
   `M2_TINT_UNTEXTURED=1` turns untextured road pieces magenta, not ground.
8. **Risk**: a cell or scatter that lost a texture is read a second time, so
   its ground and collision arrive one read later.
