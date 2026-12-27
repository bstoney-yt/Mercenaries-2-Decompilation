# Road sign faces (#1647)

A defect that spoils sign faces is found and corrected. That it is the one
the playtest saw is **Inferred**: the report has no place or screenshot.
This answers the open points of [blank-road-signs.md](blank-road-signs.md).

1. **Original: what a face is made of.** **Recovered data**, from the 360's
   `vz.wad` (its model, material, texture and layer records). It shows what
   the records hold, not how the game uses them:
   - Overhead road signs are two placed objects at one pose: a gantry (3
     models, 29 placed) and a panel with the faces (19 models, 29 placed).
     The panel has one material (`PgDiffFP`, flags 0x0080) with one
     texture, `freeway_sign_01_08` to `freeway_sign_33_40`: a 512x512 DXT1
     sheet of eight signs. The panel's texture coordinates cover part of it.
     28 gantries have a panel. The one near x 2838, z 600 has none.
   - Roadside signs and billboards are one model each (`global_signstopa`
     2653b4dd, `global_signoneway` bda34586, the `global_att_signs` models,
     billboards such as 23a1501b and a3a696c9). The picture's texture is in the
     material's slot 0. Most near materials are `PgDiffSpecNormFP`, with
     textures named and flagged as specular and normal maps in slots 1 and 2.
   - The records of these signs name no decal and no text.

   How the game draws a face from that is **Inferred**; the 360 code that
   reads these records was not traced:
   - Slot 0 is drawn as the picture, 1 as the specular and 2 as the normal
     map: from the technique's and the textures' names
     (`crates/m2-engine/src/technique.rs`).
   - The mesh's texture coordinates pick the sign from the sheet.
   - Nothing is added at run time (no decal, text or sheet made then): the
     records hold whole pictures, and the port draws readable faces from
     them alone. Tracing the code that draws these models would settle it.
   - The gantry without a panel is bare in the original.
2. **Original: a shading map at the coarsest level.** Recovered code. The
   texture loader (0x82202EC8), at level 3, when the resident mips do not
   start at the texture's full size, asks `SolidTexture_Get` 0x822047F0 for
   a shared 4x4 texture of one colour
   ([note](../ui-renderer-and-event-readers.md)). Header flag 0x10 gives
   (0.5, 0.5, 1), a flat normal, with alpha 0.5 in DXT3 and DXT5 and 1
   otherwise. Flag 0x20 gives black. Any other texture
   keeps its resident mips. `UiTexture_DropMips` 0x822034D8 does the same on
   the way from level 2 to 3. A finer level replaces it.

   That black means no highlight and no mirrored surroundings is
   **Inferred**: it takes the shader to multiply both by the specular map,
   as the port's does. So is the flags' meaning, from the textures' names.

   Recovered data: all 2,744 textures with 0x10 and 3,064 with 0x20 whose
   level 3 holds no mips at all have a level 2, so this matters at level 3
   only. No texture without either flag has an empty level 3.
3. **Ours, before.** Read at level 3, such a map gave an error
   (`texture mip` missing) and was kept as missing:
   - `material_biased` then made a highlight with no map, which the shader
     takes as full strength. Far signs washed out to white.
   - `ask_for` skips a texture that is not uploaded, and `has_texture` says
     it is known, so it stayed missing when the model came close, and for
     every other model sharing it. Path d of the earlier note.

   Drawn with the port's own renderer from the original records, level 3
   (looked at locally): the one-way sign was nearly white with its text
   lost, half of the stop sign too, the billboards' frames white. With the
   maps in, all of them draw their faces.
4. **Correction.** `Texture::solid_at` (`crates/m2-assets/src/texture.rs`) is
   the rule of 2. `AssetSource::texture_at` returns that colour, so the map
   is a texture like any other: it is read again at the level its holders
   ask for (`Res_AddLevelRef` 0x82847D98). Then the port looks again at
   which channel holds a normal map's x, which one colour cannot tell (the
   port's own means).
5. **What else changes.** Every model with such a map at level 3, not signs
   alone: no highlight and no mirrored surroundings there, where it had both
   at full strength, and its own maps once it is close. 41 materials have a
   specular map in slot 0; at level 3 they are black by the same rule, and
   were plain grey. Two normal maps with some resident mips are flat at
   level 3. Models read whole, and levels 0 to 2, are as before.
6. **Ruled out for these signs** (paths of the earlier note): b, the panel
   stands clear of the gantry's truss; c, the pictures are DXT1, which the
   port never takes for a cut-out; e and f, no extra slot, hidden flag or
   unknown vertices; g, the right nodes are shown.
7. **Unknown.**
   - Whether this is what the reporter saw. A place, or a screenshot with
     the log's `sign:` lines, would settle it.
   - Overhead panels have no shading map, so this defect cannot touch them.
     A blank one needs another cause: a failed read, or the panel, a loose
     body of its own (`_PropPhysics`), having moved. Not looked at.
   - The PC archive was not at hand; that it splits textures as the 360's
     does is inferred.
   - The size limit in `SolidTexture_Get` (0x82B7CDDC) has not been read.
     Over it a texture keeps its own mips. It could matter to the two normal
     maps of 5 only.
   - A read that fails outright is still final in the port. What the 360
     does then has not been traced.
   - Not compared with footage or in Xenia.
8. **Verification.** Tests on made-up data:
   `the_coarsest_level_of_a_shading_map_is_solid`,
   `a_shading_map_with_nothing_resident_is_solid_at_level_3`,
   `a_solid_map_gives_way_to_its_own_pixels`.

   Play: from far off, walk up to several stop signs, one-way signs and
   billboards, and to an overhead road sign. Far, a face may be blurred but
   not white. Within 20 m each must be readable. Then look at far cars and
   buildings: they shine less than before. Note the place of any sign still
   blank and keep the `sign:` and `coarse:` log lines.
