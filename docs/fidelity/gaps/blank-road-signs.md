# Blank road signs (R1, #1647)

**Update 2026-12-27:** the sign records have been read since; how the 360
draws a face from them is still inferred. Path d below is shown in the port,
for specular and normal maps rather than the picture, and corrected; b, c,
e, f and g are ruled out in the port for the signs looked at:
[road-sign-faces.md](road-sign-faces.md). The rest is as it stood before.

Unknown pending investigation · P3. Reported from the 2026-12-17 playtest:
the sign boards show no text or picture. No place, time or screenshot.
[R1](../GAPS.md#r1) lists three paths that could do it; this adds what has
changed since, a fourth path, and a log.

**The cause cannot be settled without the game's data.** Which models the
signs are, and how they carry their faces, is not known. Nothing drawn is
changed.

1. **Original.** How the 360 draws a sign's face is **Unknown**. What the
   notes have, and where the port differs:

   | 360 (recovered code) | Port |
   |---|---|
   | A segment is drawn when its slot is loaded, its LOD byte meets the view's mask and its node isn't hidden (`ModelRenderable_Render` 0x821C4498, [lod.md](../lod.md)) | One LOD for the whole model, a coarser one if any piece is missing (`CpuModel::build`, `crates/m2-engine/src/model.rs`). No face is left out alone by this unless the coarser LOD has none |
   | Draws are keyed, sorted, submitted (`Prim_AssignKeys` 0x8256B168, `Prim_Sort` 0x8256B410); the key's layout is Open ([note](../engine-memory-shaders-and-file-cache.md)) | Opaque and cut-out draws by material id, a layout of our own (`crates/m2-render/src/key.rs`) |
   | A model's textures follow its level (`ResParts_SetLevel` 0x8256E970); a resource is at the finest level anyone asks for (`Res_AddLevelRef` 0x82847D98, [streaming.md](../streaming.md)) | The same for a texture that was read once; one whose first read failed is not read again (4, d) |

   [coverage.md](../../coverage.md) has no row for signs or for models' materials.
   No note covers which of a material's texture slots, or which material
   flags, the 360 reads. The port's flags are inferred from which materials
   carry them.
2. **Ours, now.** `main` can still draw a board blank. These were all merged after
   the report:
   - #1708 and #1711 are about ground and scatter: textures freed, material
     ids reused. A placed model already asked again for a freed texture.
   - #1784 reads a coarse shared texture again whole. That is a blurred face,
     not a missing one, and it does not reach a texture that failed to read.
   - #1785 leaves out draws outside the view.
3. **Difference:** boards with nothing on them.
4. **Likely cause:** not known. None of these is shown to happen to a sign:
   - a. The base texture is not in: plain grey (R1).
   - b. The face lies on the board's plane and is drawn before it (R1).
   - c. The face is cut out by its texture's alpha, though its flags do not
     say so (R1; the port's own pick).
   - d. **A failed read is final** (new). A texture that could not be read is
     kept as such in `MaterialCache` (`insert_texture`). `has_texture` then
     says it is known, `ask_for` skips it even when something wants it whole,
     and `release` never forgets it, since no material holds it. One failed
     read at a far prop's level leaves every model that shares the texture
     grey for the rest of the run. A test shows this in the port; a read that
     fails at one level and works at another needs a texture with no resident
     mips or a passing file error, and neither has been seen.
   - e. A texture the port does not draw with. It reads slot 0, and 1 and 2
     as the technique's name says (`material_textures`). Slot 1 of an `Emis`
     technique is read but drawn only where its colour, constants 9-11, is
     above 0 (`glow_colour`). Whether any sign has such a texture is not
     known.
   - f. A primitive group left out for its vertex format, or a material left
     out for flag 0x0800 (`CpuModel::build`).
   - g. The face hangs on a node that the model's states hide.
5. **Evidence available:** the report, synthetic tests. **Missing:** the sign
   models, their materials, textures and geometry.
6. **Correction:** none. A log only (`crates/m2-engine/src/sign_log.rs`). It
   names each sign model drawn within 20 m without a layer, once a run, for
   a, c, d, e and f. b and g are not logged. If d is shown, the correction is
   to keep the wish of a texture that failed and read it again at a finer
   level, by the rule of 0x82847D98 in 1.
7. **Verification.** Tests (synthetic):
   `a_sign_drawn_without_a_layer_is_named_with_each_one`,
   `a_sign_without_its_texture_is_named` (d as well),
   `a_model_read_again_says_what_it_lacks_now`,
   `signs_go_by_a_word_of_their_templates_name`.

   Play: walk up to several road signs from far off. For each, take a
   screenshot far away and one within 20 m after five seconds there. Note
   the position and keep the log lines starting `sign:` and `coarse:`:
   - `material ... without base texture ...`: a or d. A line
     `texture <hash>: ...` gives the reason if the island's loader read it;
     the props' reader gives none.
   - `... cut out by texture ...'s alpha, not by its flags`: c. It also
     names a sign that looks right, if its texture is like that.
   - `... skips texture ... in slot ...`, `... skips glow map ...`: e. The 360
     may show nothing of it either.
   - `... groups of unknown vertices not drawn`,
     `... not drawn (flag 0x0800)`: f. By the survey of materials, those
     with the flag are coloured with the default normal map.

   No line beside a blank sign means b, g, or that it was not taken for a
   sign. A sign is any template whose name holds `sign` or `billboard`
   (invented). Not named: a sign whose template has another name, one merged
   into a building batch, and ground scatter. Then run, with the install:
   - `cargo run --release -p m2-engine --example survey -- "<install>" spot:<x>,<z>`
     for the model, then the same with `materials:<model>`.
8. **Risk:** the log looks every 2 seconds, with the one for blurry models
   ([note](blurry-close-models.md)). Each model keeps a short list of what it
   was made without.
