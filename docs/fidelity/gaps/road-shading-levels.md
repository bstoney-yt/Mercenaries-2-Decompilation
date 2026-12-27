# Far roads' highlights (#1646)

Two defects that give a far road too much highlight are found. Draft PR 1812
cures the first; the second is corrected here, on top of it. That either is
what the reporter saw is **Unknown**: there is no place or screenshot. Follows
[distant-white-roads.md](distant-white-roads.md) and
[road-sign-faces.md](road-sign-faces.md).

## Does PR 1812 cover distant roads?

Only those that share a shading map with a prop.

- **Shared map: the same fault, cured by 1812.** A far prop read the map at
  level 3, where it holds no pixels, and it was kept as missing. The cell's
  own whole copy was then dropped (`add_texture` keeps the first answer) and
  a missing map is never read again (`ask_for`). The road shone at full
  strength, unmasked, far and near. With 1812 the map is a colour that gives
  way to its own pixels. In the 360's data 19 of the 51 road specular maps
  are also named by models, mostly city and Maracaibo roads, pavements and
  bridges. No jungle, outskirt, residential or mine road map is.
- **Every other road: a path of its own, which 1812 does not touch.** The
  loader read a cell's textures whole and kept them so out to 1,000 m. They
  never went through `texture_at`, so never became a solid colour. A far
  road kept its real highlight where the 360 has none.

How strong each is differs. The highlight colour is white in every road
record. The real maps are dark: 15 looked at average 0.005 to 0.33 at level 2
(most under 0.13; the white line and the parking lot are the brightest). A
missing map counts as 1. So the first fault is much the brighter, and the
likelier white road (**Inferred**).

## Record

1. **Original.**
   - *A cell's level.* **Recovered code.** Each of a cell's 16 patches is an
     object of its own (`TerrainObject_Create` 0x82402200) with its own
     bounds: `Hib_GetBounds` 0x82278A50 gives the patch's sphere, its centre
     in the world. `HibGrid_TestCellSlots` 0x8285B030 gives it a band by the
     distance to that centre, and it asks for the cell at level 4 - band
     (`ObjModel_RequestTree` 0x8226DC38, `ObjModel_SetLevelTree`
     0x8226D6B0). A resource is kept at the finest level asked for
     (`Res_AddLevelRef` 0x82847D98). Terrain wakes within 10,000 m
     (`HibGrid_InsertObject` 0x82279920). That patches are in the grid like
     any placed object is **Inferred** from these pieces.
   - *Its textures.* **Recovered code.** The terrain type's set-level method
     (vtable 0x820CB500 +0x40, 0x821F41A8) passes the level to every
     material's textures (`ResParts_SetLevel` 0x8256E970). At level 3 a
     specular or normal map without its full size resident is one colour:
     black, or a flat normal ([road-sign-faces.md](road-sign-faces.md), 2).
   - *The distances.* **Recovered data.** All 400 cells use template
     0x80006911: Q2, Q1 and Q0 at 160, 60 and 20 m. Patch spheres are 71 to
     137 m round, 74 m at the median. So past about 234 m (and 7 m more on
     the way out) a cell is at level 3.
   - *Its roads.* **Recovered data.** Of 1,601 road and pavement materials
     1,597 have a highlight, all of colour (1, 1, 1) and power 16. All their
     specular maps have flag 0x20, all their normal maps 0x10, and none has
     a resident mip.
   - That black means no highlight is **Inferred**: it takes the shader to
     multiply the two, as the port's does.
2. **Ours, before.** Every texture of a cell was wanted whole at any distance.
3. **Correction.** `CellLevel` (`crates/m2-engine/src/stream.rs`) works out
   each patch's band with `quality_band`, takes the finest, and holds the
   specular and normal maps of the cell's roads and pavements at that level.
   `relevel_textures` reads them in, as it does for props. The solid colour
   is `Texture::solid_at` of PR 1812, so this needs that branch.
4. **What changes.** Roads and pavements only. Within 20 m of a patch's
   sphere the maps are whole, as before. Farther off they are the level 1
   and 2 mips, then one colour: no highlight and no bumps.
5. **Still different from the 360.**
   - Its other cell textures (road pictures, ground, layers) follow the
     level too. Ours stay whole: they don't bear on this report.
   - A map that a model of the world's loader also draws with stays whole
     for as long as it is loaded, so a road sharing one keeps its highlight.
     This is ours; the 360 has no such wish.
   - A map is first read whole, then swapped a moment later.
   - Full cells reach 1,000 m (invented), not 10,000 m.
   - Distances are taken from the camera, as the port does for props; the
     360's are from the player.
6. **Ruled out.**
   - *A road pass of its own.* `RoadRend_Init` 0x821FBD20 and
     `RoadRend_Draw` 0x821FBED0 do not draw roads. The winch rope, a player
     overlay and the projectile renderer make them, and they draw a line
     along points. Road pieces are drawn by `TerrainMeshRend_Draw` 0x821F53E8
     with the ground, in the same draw, with no fade of their own.
   - *The road's own LODs.* That function picks one of three by 300 m steps.
     In the data the road pieces are alike in all three, so always drawing
     the first changes nothing for roads.
7. **Unknown.**
   - Whether either defect is the white seen in play.
   - How the 360's highlight is added, and whether its low-angle strength is
     the port's. A road at levels 0 to 2 can still shine towards a low sun.
   - The PC archive was not at hand. That it splits textures as the 360's
     does is inferred.
   - A read that fails outright is still final, and still draws unmasked.
   - Not compared with footage or in Xenia.
8. **Verification.** Tests on made-up data (`stream.rs`):
   `a_far_roads_shading_maps_go_solid_and_come_back`,
   `a_cell_is_as_fine_as_its_nearest_patch`,
   `a_road_gets_its_own_map_after_a_far_prop_brought_in_a_solid_one`,
   `a_road_map_something_reads_whole_stays_whole`.

   Play: from a height, look along long roads towards a low sun, in a city
   and in the country, then drive to any white part. Far roads should not
   shine; the shine should come in between about 230 and 90 m without a
   visible jump. Roads underfoot should look as before. For a road still
   white, note the place, whether it stays white up close and with the sun
   behind, and keep the `terrain` log lines.
