# Light, sky and clouds: too bright and too cool (ChiCon009, tank view)

Reported 2026-12-29 from the tank camera in `ChiCon009`: the original (Xenia)
averages 62 to 65 of 255, ours at e5ff5c25 averages 104. The original is
yellower, its shadows look better and its sky shows clouds. **The fixes below
are not yet compared with the original in play.**

Addresses are in the Xbox 360 program. The shaders are the 360's own, read from
its shader file, which names them. All of it is in our own words.

## Which light that scene has

- **Recovered data:** the scene (about x -3100, z 394) lies inside the outline
  of the atmosphere region 0xCC376. Its `Default` record: `LightTime` 0.9 (a low
  sun), `LightIntensity` 0.45, `LightMultiplier` 1, 0.95, 0.85,
  `ScatterInscatteringMultiplier` 3.5, `ScatterExtinctionMultiplier` 1,
  `Coverage` 0.68, `Tone` 2, 2, 2, `LightBlend` 0.
- **Recovered code (0x821B5000):** those make a sun of about 0.50, 0.44, 0.31
  in display values. Ours already reckoned the same sun.
- Not excluded: that another region's outline also covers the place.

## Corrected

| | Original | Evidence | Ours, before |
|---|---|---|---|
| What the air keeps of the light behind it | Multiplied by the sun's whole colour (`LightIntensity` included), the extinction multiplier and the air's loss, each channel its own. The sun so counts twice on a sunlit surface and once on ambient light | Recovered, see "Which shaders were read"; the sun's colour is handed over by 0x821B5728 | Half-way from white to `LightMultiplier` alone (fitted to footage), and the mean loss of the three channels |
| Sunlight on a surface | The sun's own colour, not held to white. Only the light seen through the air is held, to 0..32 | Recovered, see "Which shaders were read" | A grey of the sun's brightness, held to white except on the ground |
| Sky | What the air scatters in, held to 0..32, and nothing more | Recovered: `PgSkyVP`, `PgSkyFP`, `PgSkyReflectFP` | Also half the sunlight the air keeps. That belongs to the moon's shader (`PgMoonFP`), which had been taken for the sky's |
| Clouds' light | In display values: `Tone`, blended to the sun's colour by `LightBlend`, times 1 + `PhaseScale` times a phase with g `PhaseK`, over 1 + mass x `Thickness` x `DarknessK` x 0.001; then through the air as above | Recovered: `PgCloudRenderFP1`, 0x821CF750, constant at 0x820F8BE4 | The haze's g, a scale of 1, a darkness fitted by eye, no `Thickness` or `LightBlend`, the sun always in the base |
| Refracting surfaces (heat haze, shockwaves) | Show the scene behind them, which has the air on it already, and take no air themselves | Recovered: `PgMeshRefractVP`, `PgSkinRefractVP`, `PgDiffRefractFP`, `PgDiffRefractNormFP` | The air again. With the sun's whole colour in it they would have drawn as dark patches |

### Which shaders were read

All 346 were decoded.

- **The air.** 58 vertex shaders reckon it, and all 58 multiply its loss, by
  channel, by the sun's colour and the extinction multiplier and hand that on:
  models (`PgMeshVP`), skinned models (`PgSkinVP`), terrain (`PgTerrainMeshVP`),
  low-resolution terrain (`PgLowResTerrainVP`), roads (`PgRoadVP`), scrub
  (`PgScrubVP`, `PgScrubLightVP`), billboard trees (`PgBillboardTreeVP`), decals
  (`PgDecalVP`), **water (`PgWaterVP`)**, effects (`PgFXVP`), ribbons, sun, moon,
  sky and the cloud quad, with each one's variants. The combined-mesh shader is
  counted too.
- **Sunlight.** Of the pixel shaders that use the sun's colour, 196 hold their
  result to 0..32: the `PgDiff...` family, `PgFastFP`, `PgDecal2FP`,
  `PgScrubLightFP`, `PgBillboardTreeFP`, the terrain's, `PgUnderwaterFP` and
  `PgWaterFP`. The other 8 are the refracting ones above. The sums
  were read line by line in `PgDiffFP`, `PgDiffSpecNormFP`, `PgDiffRimFP`,
  `PgTerrainMeshFP2D`, `PgScrubLightFP`, `PgBillboardTreeFP`, `PgDecal2FP` and
  `PgWaterFP`, and none of these greys the sun. The rest were only searched for
  the sun's colour and the 0..32 hold; that they sum alike is Inferred.
- **Water.** `PgWaterFP` lights the body by the sun's colour and the ambient
  light, the glint by the sun's colour and the foam by both. It then multiplies
  body, mirror and foam together by what `PgWaterVP` hands on, adds the light
  scattered in and holds the sum to 0..32. Ours does the same.

Two fitted constants (`SUN_TINT`, the clouds' darkness) and the switches that
chose between the earlier guesses are gone: `M2_EXT_SUN`, `M2_SUN_HUE`,
`M2_GLINT_HUE`, `M2_DECK`, `M2_CLOUDK`, `M2_CLOUD_MASS`.

This changes the light **everywhere**, not in this contract alone. Several of
the old values had been fitted to footage of Carmona, the villa and the night
sea, so those places need looking at again. Effects (fire, smoke, tracers) are
also dimmed by the sun's colour now, as `PgFXVP` has it.

Inferred: the clouds' mass. The original reads its own mass map there; ours
takes the cloud's opacity.

## Read and left alone

Exposure and tone map: the original's shaders (`PgToneMappingFP`, the metering
and adaptation shaders) were read against our code, and the same steps found in
both. That is a reading of code. No picture or measurement of the two was
compared. The shader also settles two points our code
called invented: the bloom is mixed in before the compression, and the
compression divides by the blurred image's luminance.

## Still different, not changed

- **Clouds' shape.** The original builds a mass map from four moving layers of
  noise with offsets, weights, coverage and shape (`PgCloudGenFP1`), draws it on
  a domed quad and marches eight steps through its thickness, with an opacity
  range of its own (`OpacitySrcMin` to `OpacityDstMax`). Ours is invented: three
  layers on a flat deck. This is the likeliest reason its clouds look real and
  ours don't. Recovered; too large for this change.
- **The air in front of the clouds.** Ours takes a quarter of it, on a quad of
  fitted size. The original takes all of it; its quad's size is not traced.
- **Shadow distances.** The original's four slices are 10 m x 1, 3, 9 and 27
  long, so they end about 10, 40, 130 and 400 m off (0x82569970 and the function
  before it, factor at 0x820C7A20), and the last fades out over 50 m
  (0x820B7FB8). Ours end at 10, 30, 80 and 200 m and fade over 20 m. Recovered.
  Left alone because twice the distance means more shadow drawing, and its cost
  in the game could not be measured here. The near slice is the same, so this
  does not explain why near shadows look better in the original.
- **Monochrome ramp weight.** The original takes it from the ramp's own alpha at
  each pixel; ours takes one value for the whole picture. The alpha is even in
  all 56 region records, so it only shows in scripted light (strikes, hijacks).
- **Seen through the water.** The original also dims the scene showing through
  the water by the air and the sun's colour, a second time; ours leaves it as it
  is. Recovered (`PgWaterFP`).
- **The glint in shadow.** The original keeps a quarter of the sea's glint in
  shade; ours lets it go out. Recovered (`PgWaterFP`).
- **Sky against drawn things.** `PgSkyFP` also blends into what is already drawn
  by its depth. Not ported.

## Verification

- `the_sky_shows_only_what_the_air_scatters_in`,
  `the_air_multiplies_what_it_keeps_by_the_suns_colour_per_channel`,
  `the_sea_takes_the_suns_colour_as_the_land_does`,
  `clouds_take_the_suns_colour_with_the_air` and
  `a_refracting_surface_shows_the_scene_as_bright_as_it_is`
  (`crates/m2-render/tests/gpu.rs`, on a graphics card).
- `the_sky_is_the_airs_own_light_alone`,
  `light_through_the_air_takes_the_suns_colour_per_channel`,
  `a_refracting_surface_takes_no_air` and
  `clouds_are_lit_by_their_own_phase_and_blend`
  (`crates/m2-render/src/gpu/shader.rs`, without one).
- `clouds_take_the_records_own_light_fields`
  (`crates/m2-engine/src/atmosphere.rs`).
- A rough offline sum of this record over an invented scene of ground and sky,
  without clouds, went from about 100 to about 79 of 255 and turned yellower.
  It shows the direction only; it is not a comparison.
- **Play:** start `ChiCon009`, take the tank and compare brightness, tone and
  sky with the original. Then look at a night sea, Carmona by day, the villa and
  an explosion after dark.
