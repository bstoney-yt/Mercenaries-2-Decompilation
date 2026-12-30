# The sky's clouds: made by a rule of our own (ChiCon009)

Reported 2026-12-29: the original's sky shows real looking clouds, ours does
not. Ours were three invented layers on a flat deck. They are now made by the
original's rule. **Not yet compared with the original in play.** The light on
them and the air's colours came with
[level-light-and-sky.md](level-light-and-sky.md).

Addresses are in the Xbox 360 program. The shaders are the 360's own, read from
its shader file, which names them. All of it is in our own words.

## The original's rule, which ours now follows

| | What it does | Evidence |
|---|---|---|
| Fields | An atmosphere record's cloud fields are handed to the sky one for one, blended field by field as records change, and held: coverage and shape 0..1, thickness 0..500 m, `PhaseK` -1..1, opacity ranges 0..1 | Recovered code: 0x8224C060, 0x821CD200, 0x821CD6A8 |
| Mass map | Every frame, a 512 x 512 map of one byte a texel is drawn from four layers of one noise texture, `cloud_noise`: its alpha, red, green and blue, each at its own offset | Recovered code: 0x821CE450, 0x821CEA28, `PgCloudGenFP1` |
| Layers | `Layer1_Scale` to `Layer4_Scale` are weights, not sizes: they are divided by their sum | Recovered code: 0x821CEA28 |
| Cover and shape | What exceeds 1 - `Coverage`, over `Coverage`, is x. The mass is x squared by the share `Shape`, and a quarter circle rising from 0 to 1 by the rest | Recovered code: `PgCloudGenFP1` |
| Movement | `Scroll_U` slides layer 1 along u and `Scroll_V` layer 2 along v, in repeats a second. Layers 3 and 4 stand, so clouds change shape as they go. A change of record changes the speed; the offsets only start over with a reset | Recovered code: 0x821CD800, 0x821CD518 |
| Deck | A flat disc round the camera that goes where it goes. Its middle is 750 m up, its underside half of `Thickness` lower. The map repeats every 5,600 m. It fades by the square of the distance from 4 km to nothing at 7 km | Recovered code: 0x821CD518, 0x821CEDD0, 0x821CFE58, `PgCloudRenderVP1`; constants 0x820BB644, 0x820F8C88, 0x820F8DAC, 0x820F8DA8 |
| Thickness | The mass is how far a cloud hangs from the deck's top. A ray goes from underside to top in steps of an eighth until it meets the cloud, and takes the mass there | Recovered code: `PgCloudRenderFP1` |
| Opacity | `OpacitySrcMin`..`OpacitySrcMax` of mass becomes `OpacityDstMin`..`OpacityDstMax`; only the end result is held to 0..1 | Recovered code: `PgCloudRenderFP1` |
| Light | As in the other note, now with the mass at the point met. Before, ours took the opacity for the mass | Recovered code: `PgCloudRenderFP1`, drawn by 0x821CEDD0 |
| Air | All of it, not a quarter. The vertex shader measures from the eye's place in the world to a point given relative to the eye, so the air on the clouds depends on how far the camera is from the world's middle. This looks like a slip of the original; it is kept | Recovered code: `PgCloudRenderVP1`, 0x821CEDD0. That the constant it reads is the eye's place in the world is Inferred, from `PgSkyVP` using it so |
| Composite | The clouds are drawn into a picture of half the frame's size, `CloudOut`, and a second pass with shaders of its own lays that picture over the frame. Not ported: ours draws them straight onto the sky | Recovered code: target set up at 0x821CE450, filled by 0x821CEDD0 (`PgCloudRenderVP1`, `PgCloudRenderFP1`), laid over by 0x821CF750 (`PgCloudRenderVP2`, `PgCloudRenderFP2`) |
| Order | After the sky and the sun's disc | Recovered code: 0x821D0A28 |

**Recovered data**, record `Default` of region 0xCC376, the light of the
`ChiCon009` scene: `Coverage` 0.68, `Thickness` 75, `Shape` 1, `PhaseK` 0.79,
`PhaseScale` 0.36, `DarknessK` 100, `Tone` 2, 2, 2, `LightBlend` 0, opacity from
mass 0..0.34 to 0..1, scroll 0.008 and 0.008, layers 8, 4, 2, 2.

The game reads the fields and the noise from the player's own files as it runs;
nothing of either is in the repository.

## Inferred

- Clouds are laid over the sky by their opacity, in display values.
- The mass map repeats beyond its edges.
- The noise slides with the game's own step. Whether the original's stops in a
  pause was not traced.
- The march is eight steps: read from the step's size, not from its loop count.
- A record with `OpacitySrcMin` equal to `OpacitySrcMax` (some of the 56 have
  both 0) divides by nothing in the original. Ours gives any mass above it full
  cover.
- The sea does not mirror clouds: the original skips them when a flag is set
  that looks like the mirror's own pass.

## Known differences, and what is not known

- The original draws clouds at half resolution and lays them over the frame
  (0x821CF750). Ours are drawn at full resolution, so their edges are sharper.
- The original reckons the air at the disc's corners (64 rings of 32), ours at
  each pixel.
- Whether the original's map is shifted by half a texel was not checked.
- `ShadowK` is read from the record, but no shader read here uses it.
- The noise picture itself was not looked at: no `cloud_noise` was found in the
  360 archives searched. The name is the program's; ours loads the texture of
  that name from the player's PC files.

## Also corrected

Far from the world's middle the sky's rays were turned by several pixels by
rounding, because each was taken through a point 0.2 m from the eye. Cloud edges
would have jumped as the camera moved. They now go through the far plane. This
is a fault of ours, not a behaviour of the original.

Gone with the invented clouds: `M2_CLOUDS=old` (`off` stays), `M2_CLOUD_FADE`,
`M2_CLOUD_REACH`, `M2_CLOUD_OPACITY`, `M2_CLOUD_AIR`, `M2_CLOUD_FILL`,
`M2_SKY_QUAD`, `M2_SKY_QUAD_CLOUDS` and `M2_SEA_SKY`.

## Verification

- Without a graphics card: the tests in `crates/m2-render/src/clouds.rs`
  (weights, cut, movement, height, fade, opacity, darkness), four in
  `crates/m2-render/src/gpu/shader.rs`, and
  `clouds_take_their_shape_and_cover_from_the_record`,
  `clouds_slide_on_from_where_they_are_as_the_region_changes` (through the
  call that gives the game's light to the renderer) and
  `clouds_take_the_records_own_light_fields` in
  `crates/m2-engine/src/atmosphere.rs`.
- On a graphics card, `crates/m2-render/tests/gpu.rs`:
  `a_clouds_mass_is_the_weighted_layers_cut_by_the_coverage`,
  `clouds_change_as_their_layers_slide`,
  `a_ray_meets_the_side_of_a_thick_cloud`,
  `clouds_stand_still_far_from_the_worlds_middle`,
  `clouds_fade_out_before_the_horizon`,
  `clouds_cover_the_suns_disc_by_their_opacity` and
  `clouds_take_the_suns_colour_with_the_air`.
- **Play:** in `ChiCon009` look at the sky for a minute: compare the size, cover
  and softness of the clouds, how fast they move and change, and how they fade
  towards the horizon. Then the same at sea by night and on Carmona by day,
  because every region's clouds change.
