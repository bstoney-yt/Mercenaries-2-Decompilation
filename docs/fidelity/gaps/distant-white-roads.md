# Distant roads draw white (issue 1646)

Unknown pending investigation · P2. Seen in play on 2026-12-17, with no place,
screenshot or log. **The cause is not found, and it can't be settled without
the game's data and a play test.** No drawing was changed; the log now names
more of the ways a road can be put up pale. Evidence levels are those of
[the fidelity README](../README.md).

**Later findings are in [road-shading-levels.md](road-shading-levels.md)**: two
defects of far roads' highlights corrected, and points 1 and 3 of the record
below replaced (`RoadRend` does not draw roads; the 360 draws road pieces with
the ground).

## Can `main` still draw a far road white?

Yes, by the ways below. None is shown to be what was seen. "Pale" is the flat
(0.6, 0.6, 0.6) of `material_biased` (`crates/m2-engine/src/model.rs`,
invented); draft PR 1680's test read it as 203 of 255 unlit.

| Way | Now | Named in the log |
|---|---|---|
| Texture freed before the cell arrives | corrected (PRs 1708, 1711) | `stream: ... reading it again` |
| Reused material id (issue 1645) | corrected (PR 1711); it reached ground, not road pieces | `(ground) draws with material ...` |
| Base texture could not be read | **still pale**, and not read again in the session | `draws without textures [...]` |
| The road's record names no base texture | **still pale** | was silent; now `draws with no base texture` |
| Highlight map could not be read | **highlight and reflection unmasked**, where the record has them; how much shows goes by the angle, so by distance too | was silent; now `draws without its highlight map` |
| The GPU's texture array is full | the material's map is white | `textures: more than ... in use, one drawn white` |

A failed read stays failed even if a later one works: `add_texture` and
`add_texture_at` keep the first answer, and a prop's read at a level
(`load_model_textures_at`) drops its error unlogged. Whether any road texture
fails to read is not known.

PR 1785 leaves out draws whose bounding sphere is out of view. It changes no
material, so it can't turn a road white.

Only the flat grey (a base texture not read, or none named) looks the same at
any distance: such a road stays pale up close. If the road is right up close
and white only far off, look at these instead:

- **An unmasked highlight** (its map not read, in the table): it goes by the
  view's angle to the road, so it can show far off and not up close.
- **Highlight at a low angle**, its map in place. Looking along a flat road
  towards a low sun, the Blinn-Phong term (`m2-render` `gpu/shader.rs`, `spec_light`) is strongest
  far off. It is added in linear light, where the mirrored cube and emissive
  maps are added in display values. No note says which the 360's highlight
  uses, so it is left alone.
- **Air.** Roads and the ground beside them take the same haze
  (`through_air`), so only the road being white speaks against it.
- **Low-resolution tiles**, past 1,000 m: the island map alone, no road pieces.
- **The road texture's own small mips.** A complete stored chain is used as it
  is (`complete_mips`), so a pale small mip in the data would show.

## Record

1. **Original**: a road renderer of its own, `RoadRend_Init` 0x821FBD20 and
   `RoadRend_Draw` 0x821FBED0, with shaders `PgRoadVP` and `PgRoadShadowVP`
   (Traced: the names only,
   [renderer notes](../renderer-water-trees-terrain-and-ui.md)). What it draws,
   its material and any fade are **not read**, nor whether it draws the road
   pieces laid in the cells. Terrain takes `FadeDistances` (0x821F4540); the
   cells' are -75 to 300 m, detail 15 to 20 m, tiling 2 m (Traced and read
   from the data, [lod.md](../lod.md)). Full terrain shows where its
   `TerrainObject` is awake, the low-resolution tile elsewhere (Traced).
2. **Ours**: roads are pieces of the cell's mesh drawn like models
   (`TerrainSurface::Surface`, `overlay_material`), with a depth bias. They
   have no fade of their own: `TerrainFade` goes to the ground pieces only.
   Full cells reach 1,000 m (`detail_radius`, invented).
3. **Difference**: no separate road pass. Road pieces always draw at their
   finest level (`lod_ranges(0)`), though the data repeats them for three
   levels; the 360's rule for picking one is not traced. Full terrain goes by
   an invented distance, not hibernation. Whether roads should fade into the
   colour map as the ground does is unknown. Road
   textures are wanted whole at every distance (`want_whole`), so a coarse
   level a prop left does not last.
4. **Likely cause**: not known.
5. **Evidence available**: none from the report; synthetic tests only.
6. **Correction**: none. Log lines only.
7. **Verification**:
   `a_road_whose_texture_cannot_be_read_draws_flat_grey_and_is_named` and
   `a_road_with_no_base_texture_or_highlight_map_is_named` (`stream.rs`), with
   `a_tinted_road_and_a_record_not_drawn_are_not_named` for false lines. They
   show what is drawn and named, not the cause.
   **Play:** look down a long road from about 20, 100, 250 and 500 m, with a
   screenshot at each and the log kept. Note the time of day, the weather,
   which way the sun is, and whether the ground beside the road is white too.
   Turn round and look the other way: a highlight goes, a missing texture
   stays. If it is white, run again with `M2_TINT_UNTEXTURED=1` (roads with no
   base texture turn magenta) and `M2_LOG_TERRAIN=<cell>`.
8. **Risk**: none to the picture. If many records name no base texture by
   design, the log gets a line for each as its cell loads.
