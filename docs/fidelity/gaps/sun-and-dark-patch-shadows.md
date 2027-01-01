# Shadows: the dark patch, the sun maps' filter, bias and reach

Reported 2026-12-29 from the tank camera in `ChiCon009`: the original's
shadows look much better than ours. **The changes below are not yet compared
with the original in play.**

Addresses are in the Xbox 360 program. The shaders are the 360's own, read
line by line and told here in our own words.

## What was found first

The sun's shadow maps do not explain it near the camera. The original's are
1024 texels across; ours are 2048, and in the first slice a texel of ours
covers about 1 cm of ground where one of the original's covers about 1 to
1.7 cm (Inferred: reckoned from both fits, not measured).

What the original has near the camera and ours lacked is a **second kind of
shadow**: a soft dark patch under every person on foot and every vehicle,
there whatever the sun does. It is what seats a tank on the ground. That this
is what Brendan saw is Inferred.

## Corrected

| | Original | Evidence | Ours, before |
|---|---|---|---|
| Dark patch: who has one | Objects whose template has a `BlobShadow` record. In the 360's template database 105 records serve 956 templates: every person (all the same one) and cars, trucks, tanks, bikes, helicopters and trailers | Recovered code: reader 0x823F4680, made by 0x823FCB98, `ModelRenderable_Setup` 0x821C74D0. Recovered data: the 360's records | None drawn |
| Dark patch: who has none | Anyone in a seat (they have a parent in the rider links, 0x836540FC): in or on a vehicle, at a placed gun. Anyone whose body is limp. Records with no texture | Recovered: `Rider_SyncInVehicleFlag` 0x8229B478, asked again when they have got on (0x822A0958), got off (0x822A2648), go limp (0x82427828) and get up (0x824279F8); 0x821C74D0 | None drawn |
| Dark patch: where | A box centred `Translation` from the middle of the foot of the model's bounds, `Scale` metres large. With `ScaleRelativeToBBox` its x and z are shares of the bounds, its height still metres. A `Scale` of next to nothing (squared length under 1e-4) counts as 1, 1, 1 | Recovered: 0x821C4A08, 0x821C74D0, 0x820B7A44 | None drawn |
| Dark patch: how dark | Whatever of the scene lies in the box keeps 1 - (1 - texture) x 0.6 x (1 - 2h) x 0.7 x `Darkness`, h from -0.5 at the box's foot to 0.5 at its top. Fades from 50 m of view depth to nothing at 200 m | Recovered: `PgBlobShadowFP` | None drawn |
| Base distance, set by the scripts | The first slice's length, and so every slice's: the briefings set 2 m (slices of 2, 6, 18 and 54 m) and put back what was there | Recovered code: `Graphics.SetShadowBaseDistance` 0x82318038, 0x82569110. Recovered data: scripts `vz_51ee8f14` and, 10 on a reset, `vz_b4420059` | Taken from the scripts and not used |
| Sun shadows' filter, models and ground | Nine texels compared and weighed by where the point lies among them: a box two texels wide | Recovered: `PgDiffFP`, `PgTerrainMeshFP2D`. Texels are read singly, 0x82574920 | Nine blended samples a texel apart: about four texels wide |
| Sun shadows' filter, water | The four texels round the point, blended | Recovered: `PgWaterFP` | As models |
| Where a surface asks for its shadow | At its own place | Recovered: the same shaders | Moved 1.5 texels along its normal, so shadows began away from what cast them |
| Bias, in the maps | 2.5 x the depth's slope, and 2^-20 of the depth range | Recovered: 0x82574A10, set by 0x82596A50 and 0x82596988 from the tables at 0x82DE8CA8 and 0x82DE8CB8, **first slice only** (see below) | 2.0 x the slope, and an eighth of that constant |
| Slices | 10, 30, 90 and 270 m long, each three times the last, so they end about 10, 40, 130 and 400 m off | Recovered: 0x82569110, 3.0 at 0x820C7A20; base distance 10 by default (`Graphics.SetShadowBaseDistance` 0x82318038) | Ended at 10, 30, 80 and 200 m |
| Fade at the end | Over the last 50 m | Recovered: 0x821B5728, 50 at 0x820B7FB8 | Over the last 20 m |

The four-sample sum we take gives exactly the original's nine weights
(`shadows_are_filtered_as_the_games` works them out), for four texture reads
in place of our earlier nine.

## What the longer reach may cost

The slices and the fade are in a commit of their own, "Sun shadows reach 400 m
in the original's slices", so they can be left out without the rest.
Tried on main 1ad4b077: the code comes away cleanly, only this note conflicts,
and the tests of m2-render pass, on a graphics card too.

It was **not measured**. Each slice's map is the same size as before, so
filling it costs about the same; what grows is how many casters reach it. The
ground the slices cover grows about 1.9 times in the second, 2.8 in the
third and 4.3 in the fourth, and every caster is drawn into each slice it
reaches, at its finest level of detail (see
[city-frame-rate.md](city-frame-rate.md)). So the two far maps may take up to
about 3 to 4 times the draws they did where the city is evenly dense, less
where the draw distance already ends things sooner. The city should be
watched, and phones too. The longer slices also spread the second to fourth
maps over more ground than before, so shadows there are a little coarser than
they were, and still finer than the original's. No draw distance was changed.
In a briefing that sets 2 m the shadows now end about 80 m off, as the
original's do, where ours went on to 200 m: nearer, for sharper ones close by.
The log's `pace:` line has the shadow stage's time and draws.

The dark patches cost one small pass and, where no water is in view, a copy of
the depth buffer.

## Inferred or ours

- **Inferred:** that the patch multiplies the frame. Its shader writes white
  where nothing changes, which fits nothing else; the blend state itself was
  not traced. The original's frame holds display values and ours linear light,
  so ours raises the share kept to the power 2.2.
- **Inferred:** someone sitting on a bench or another thing they use has none
  either. The original seats them the way it seats a rider (0x822D2DD8); that
  this makes the same link was not followed to its end.
- **Inferred:** someone killed in their seat has none while their death plays
  there: they are still in the seat, and going limp after it leaves none
  either. That the original's link lasts through that death was not read.
- **Ours:** someone knocked down whose body has not gone limp keeps the patch.
- **Inferred:** all four slices take the first slice's bias. Entries two to
  four of both tables were not found in what can be read.
- **Ours:** records are looked up by model, not by template. In the 360's data
  263 of the 266 models have a single record; for the other three we take that
  of the lowest template id. Ten templates without a record share a model with
  one that has it, and so get a patch the original doesn't draw. A person in a
  model no template names takes the people's record.
- **Ours:** all patches are laid after the solid world, before water and
  glows; the original lays each right after its own model. Where two patches
  or a patch and a later-drawn object meet, the pictures may differ.
- **Ours:** the video menu's shadow switch turns off the sun's shadows, not the
  patches. Whether the original's menu has one was not looked at.
- **Not checked:** that the PC's template database holds the same records. The
  program reads the installed game's; only the 360's could be read here. The
  `--dark-patch-check` tells whether she and a vehicle get theirs: in the
  installed game she and a Stryker did (see Verification).

## Still different, not changed

- **Map size.** 1024 in the original (`ShadowBuffer_Init` 0x825747B0), 2048 in
  ours. Ours is finer; with the same filter in texels our edges are now as
  sharp as the original's or sharper.
- **Fit.** The original fits each slice's box to its eight corners in the
  sun's space (0x8256A0B0, `View_BuildShadowSplit` 0x82569B80), so its texels
  move with the camera. Ours fits a sphere and moves by whole texels, which
  keeps edges still.
- **How far toward the sun casters are taken.** 300 m beyond the shadow
  range's box in the original (0x820CC0D4), 400 m beyond each slice in ours.
- **Which side casts.** The original's shadow pass leaves out one side of each
  triangle (0x82574A10, 0x82574B50; that it is the side away from the sun is
  Inferred). Ours draws both.
- **Scrub and billboard trees** take the water's four texels in the original
  (`PgScrubLightFP`, `PgBillboardTreeFP`). Ours take the models' filter: our
  materials don't tell them apart.
- **Other owners of a patch.** Vehicles standing as plain props (scenery made
  by the layers) get none in ours.
- **Coming up.** A vehicle the original fades in over 0.75 s has its patch's
  darkness scaled by the fourth power of how far up it is. Recovered code:
  0x82261F28, the darkness read from the record at 0x83654EE0 +0x20. Ours fades
  such vehicles in since 2026-12-31 ([vehicle-fade-in.md](vehicle-fade-in.md)),
  but their patch lies there at full strength from the start, for up to
  0.75 s too dark under a vehicle still coming up. Not done yet.
- The light itself is the subject of
  [level-light-and-sky.md](level-light-and-sky.md) and changes how strong every shadow
  looks: a shadow takes away the sun's share alone, there and here.

## Seen in our own pictures

A made-up scene of plain boxes, drawn on a graphics card before and after
these changes (2026-12-30, no game content; nothing here was held against the
original). They were drawn for pull request 1959, from main 7553ee78, and not
drawn again. The code of the patches and the sun's shadows is the same here;
main's renderer has since gained the fade-in of vehicles and materials that
only cast:

- In the sun and in a building's shade, a soft dark patch lies under the
  vehicle and at the person's feet, and darkens the lowest part of what stands
  in its box. In the shade nothing marked their feet before.
- Shadow edges near the camera are sharper.
- Shadows lie behind the pillars beyond 200 m, where there were none.
- **A fault to watch:** a wall the sun only grazes (about 15 degrees) is up to
  12 of 255 darker, unevenly, within about a metre of its edge towards the sun,
  about 80 m off. Before there was none of it. Likely the filter reads past
  the edge, where the recovered bias is small (Inferred). Whether the
  original shows the same is not known.

## Verification

- `records_are_read_shared_by_their_templates` and
  `the_box_stands_about_the_foot_of_the_model`
  (`crates/m2-engine/src/blob_shadow.rs`).
- `a_dark_patch_lies_under_who_stands_and_every_vehicle_but_no_rider`
  (`crates/m2-alpha/src/scene.rs`): someone standing, in a gunner's seat, limp,
  aboard and dying in their seat. Someone using a thing:
  `called_over_they_walk_sit_the_duration_and_get_up`
  (`crates/m2-alpha/src/npc.rs`).
- `only_a_patch_that_darkens_the_picture_passes`
  (`crates/m2-alpha/src/dark_patch_check.rs`), for the check in the game,
  `--dark-patch-check`: it takes the picture of her feet and of a vehicle's
  foot with and without that one patch and wants it darker for it. It says
  nothing of whether it is as dark as the original's. Played in the game for
  pull request 1959 (main 7553ee78, 2026-12-31), it failed without the patches
  and passed with them, under her and under a Stryker. For
  pull request 1982 (main cb80c72b, 2027-01-01) it failed without them, and
  with them it was not run, the server being too busy. On main 1ad4b077 it
  has not been played yet.
- `boxes_out_of_view_or_past_the_fade_are_left_out`,
  `a_point_is_taken_into_its_box_and_its_depth_along_the_view` and
  `the_shader_is_valid` (`crates/m2-render/src/gpu/blob.rs`).
- `the_scripts_shadow_base_distance_shortens_the_suns_shadows`
  (`crates/m2-alpha/src/mission.rs`) and
  `a_shorter_base_distance_shortens_every_slice`
  (`crates/m2-render/src/gpu/shadow.rs`).
- `shadows_are_filtered_as_the_games` (`crates/m2-render/src/gpu/shader.rs`).
- `casters_are_pushed_back_as_far_as_the_games` and
  `cascades_cover_their_slices` (`crates/m2-render/src/gpu/shadow.rs`).
- On a graphics card: `a_blob_box_darkens_the_ground_inside_it` and
  `lit_ground_does_not_shade_itself` (`crates/m2-render/tests/gpu.rs`).

## Play check

Start `ChiCon009`. In the tank view, compare the ground under and round the
tank with the original, then a soldier's feet, then a building's shadow edge
nearby. Look for speckled shading on lit walls and slopes (too little bias)
and for shadows parted from what casts them (too much). Then drive the city
and watch the frame rate, with and without the reach commit.
