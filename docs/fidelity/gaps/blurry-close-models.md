# Buildings, rubble and signs blurry close by (#1754)

Unknown pending investigation · P1. Seen in play on 2026-12-24 in Maracaibo,
between about x 2650 z 1150 and x 2880 z 1110: a burnt-out ruin by the road
and its rubble were blocky, their edges melted into blobs, and a no U-turn
sign was very low resolution. Intact buildings, the road and people beside
them were sharp. Streaming was not backed up. The log named no model or
texture.

**The cause of what was seen is not shown.** One fault that would look like
it was found in our texture cache and corrected: a texture shared with a far
prop stayed at the prop's level (4, below). That the ruin, rubble or sign
share one is not shown, so the gap stays open until it is played. A log names
what is below its finest level close to the player.

1. **Original** (recovered code, [streaming.md](../streaming.md),
   [lod.md](../lod.md)):
   - An object's band goes by its distance and its model's radius alone
     (0x8285B030). Within `Q0Distance` + radius (20 m by default) its model is
     at level 0, the finest (0x8226D6B0). No separate rule for a ruin, a
     destroyed state, rubble or a sign is in the notes.
   - A model's textures follow its level (`ResParts_SetLevel` 0x8256E970).
   - A resource more than one thing asks for is at the finest level any of
     them asks for (`Res_AddLevelRef` 0x82847D98).
   - A model's level of detail goes by view depth, no finer than its tier
     allows (`Model_LodForDistance` 0x821C2048). A segment is drawn when its
     own geometry is loaded (`ModelRenderable_Render` 0x821C4498).
     A destroyed state is other nodes of the same model (from samples), so
     it takes the model's level (inferred).
   - Which of the port's two loaders below stands for the ruin, its rubble
     or the sign is Unknown.
2. **Ours:**
   - The state layers' props follow the bands, wrecked or not
     (`band_levels`, `crates/m2-alpha/src/props.rs`).
   - The island's own placed objects are read whole, whatever their distance
     (`Loader`, `crates/m2-engine/src/stream.rs`). That is finer than the
     360, never coarser, except as in 4.
   - One level of detail is taken for the whole model, the finest with all of
     its geometry (`has_lod`, `crates/m2-assets/src/model.rs`). One missing
     piece, of either state, puts both states at a coarser one. The 360
     leaves out only that piece.
3. **Difference:** as reported.
4. **Likely cause:** not known. Candidates, none shown to happen with the
   game's data:
   - **A shared texture left coarse (corrected).** Both loaders share one
     texture cache, and the wish of the island's loader for a texture whole
     was lost in three ways, against the 360's rule in 1:
     - A far prop (or a vehicle) had brought it in at level 3: the whole one
       that came after was dropped (`MaterialCache::add_texture`,
       `crates/m2-engine/src/model.rs`).
     - The loader had sent it before, it was freed, and a prop read it again
       coarse: the loader did not send it again.
     - A close prop had read it at level 0 and then went off: it was read
       again at the prop's coarser level.

     It would hit some objects and not others beside them, with streaming
     idle, as seen.
   - The ground scatter reads its textures at most 256 wide (invented,
     `TextureLimits`). The loader sends each texture once, so a model sharing
     one gets it at 256.
   - A texture with a streamed tier missing or of the wrong length falls
     back to its small resident mips without a word (`texture_from`,
     `crates/m2-engine/src/assets.rs`).
   - A texture that fails to be read again at a finer level is not asked for
     again until its holders change (`relevel_textures`, `model.rs`).
   - A model with a piece missing, as in 2.
5. **Evidence available:** the report, synthetic tests. **Missing:** the
   ruin's, rubble's and sign's models and textures, which loader places them,
   and the level and size each texture was at.
6. **Correction made:** the cache keeps that wish (`MaterialCache::want_whole`)
   for each texture the island's loader sends and for those of each model,
   cell and scatter it brings, sent with it or not. `relevel_textures` then
   reads the texture again at level 0 and puts it in every material drawing
   with it. Still different from the 360:
   - The island's objects want their textures whole at any distance; the
     360's by their band.
   - The wish lasts until the texture is freed. The 360 drops a reference as
     its holder goes (`Res_DropLevelRef` 0x82847E50), and the resource goes
     coarser.

   Not corrected: the scatter's cap, a tier not found, a failed read not
   tried again, a piece missing (4).
7. **Verification.** Tests (synthetic):
   `a_shared_texture_a_far_model_left_coarse_is_read_whole` (the first two
   ways in 4), `a_shared_texture_stays_whole_as_the_other_model_goes_off`
   (the third), `a_texture_of_props_alone_follows_their_level`,
   `a_texture_read_whole_is_not_named`,
   `a_ruins_coarse_geometry_is_named`,
   `a_loose_objects_coarse_model_is_named_where_it_lies`,
   `what_is_coarse_is_named_where_it_is_drawn`,
   `a_scatter_texture_is_named_once_whatever_the_cell`,
   `a_wreck_close_by_asks_for_the_finest_level`,
   `a_damaged_state_follows_its_models_level_of_detail`.

   Play: in Maracaibo go from about x 2650 z 1150 to x 2880 z 1110, coming
   from far off, not starting there. Stand within 20 m of the ruin, its rubble
   and the sign for five seconds each. Keep the log, a screenshot and the
   position of each. The lines to keep start with `coarse:`; each model and
   texture is named once a run. Ground scatter is named by texture, with the
   cell it was first seen in; its models are not kept, so none is named:
   - `placed object ..., read whole ...: texture ... is 64x64 of 512x512, read
     at level 3, level 0 asked for`: a shared texture still to be read whole.
     Still blurry seconds later, that read failed.
   - The same with `level 3 asked for`: the shared texture fault is not gone.
   - `... is 256x256 of 1024x1024, read at level 0, ...`: a width cap
     (the scatter's), or a tier not found.
   - `prop ..., read at level 2, level 0 asked for ...`: the model is still to
     be read again.
   - `prop ..., read at level 2, level 2 asked for ...`: the band is too
     coarse for where she stands.
   - `... geometry is LOD 1, finest 0`: a piece of the model is missing.

   No such line beside a blurry object means that it is drawn at its finest,
   or by something the log leaves out: vehicles, people, roads, ground, the
   trees' far stand-ins and walls on their way down. The island's loose
   objects (signs and the like may be these; not checked) are named where they
   lie, touched or not, and props and their pieces where they are drawn. Then
   go there again with `M2_WHOLE_PROP_MODELS=1`, which reads every prop
   whole: if the blur goes, a prop's level is behind it.
8. **Risk:** more textures are kept whole than before, so more memory is
   used: at most what it was when the island's object came in first. The log
   looks every 2 seconds at what is within 20 m (invented: the period, and
   measuring 20 m from the bounding sphere of the model, or of its nearest
   piece drawn, for every template), and names what is coarse twice in a row.
   Ground scatter over 256 wide is always named.
