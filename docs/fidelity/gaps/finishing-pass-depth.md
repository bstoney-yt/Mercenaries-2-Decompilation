# Anti-aliasing did nothing, and everything was in far focus

Added 2027-01-01, from a study of the renderer. Class: Visual discrepancy.
Priority: P1 (every frame of the world). Fixed, **not yet played**.

## Ours, before

The glow pass (`encode_glows`, `m2-render` `gpu/mod.rs`) discarded the frame's
depth when it ended, whether the frame had a glow or not. The finishing pass
reads that depth afterwards, and wgpu 30 clears a discarded texture to 0
before it is next read, which in our reversed depth is the far plane. So:

- the anti-aliasing found no edge and changed nothing;
- the depth of field softened everything as it does the distance, 60 % of the
  half-size copy, near things too;
- the motion blur was right for a turning camera (that needs no depth) and
  far too small near a camera that moves.

The water and the heat haze were right: they read a copy taken earlier.

## The original

| What it does | Source | Level |
|---|---|---|
| Makes a texture of its own for the depth, `DepthBufferCopy` | 0x82565FE0 | Recovered code |
| Draw-list command 13 copies the depth buffer into it. The call gives no clear flag | 0x8256CC38, copy call at 0x8256CFC0 | Recovered code |
| The sky, the water surface and the heat shimmer put that command in the list | 0x821D0A28, 0x821D7078, 0x821BEE20 | Recovered code |
| The anti-aliasing takes the copy as its second texture | set at 0x82565FE0, drawn by 0x82567BE8 | Recovered code |
| The composite (depth of field, motion blur) takes it as its seventh | set at 0x821BB010, drawn by 0x821BD348 | Recovered code |
| Both shaders name a `depthMap` parameter | `PgAntiAliasingFP`, `PgToneMappingFP` in `shaders.bin` | Recovered data |

So these effects are given the scene's depth in the original.

**Not established:** the order of copy and finishing pass within a frame, and
whether the sky records its copy in every frame (it skips it on a flag of the
view). The copy may lack what is drawn after the sky, water or shimmer; ours
holds every solid surface. No picture of the original was compared, so this
note does not say that it is sharper or softer than ours.

## The change

The glow pass stores the depth. No strength, distance or threshold changed.
Where something fades in, the pass already lays its depth again, so that is in
it too. Water, glass and glows write no depth, as before: to these effects such
a pixel lies as far off as the solid surface behind it.

## Measured (RTX A2000, Vulkan, 64 x 64 pictures)

| | Discarded | Stored |
|---|---|---|
| Pixels the anti-aliasing changes on a slanted edge 3 m off | 0 | 94 |
| Most a pixel at an edge 10 m off changes with the focus on (of 255) | 48 to 54 | 0 |
| The same 400 m off | 48 to 54 | 48 to 54 |
| Soft pixels at an edge 10 m off, camera 1.5 m sideways, blur scale 2.5 | 0 | 14 or 15 |

The same in a frame with nothing else, a glow, water, or the surfaces part
faded in. The blur scale is ten times the normal 0.25, to show in so small a
picture.

With all three effects idle, stored and discarded gave the same picture to the
byte with nothing else, a glow and a fading surface. With water they differed
no more than two pictures in a row do, as its waves move with the clock.

**Cost**, measured in the same way at 2560 x 1440 (a few plain surfaces, four
rounds of about 129 frames each way, in turn): the timed
passes together took 1.52 to 1.80 ms of GPU time with the depth stored and 1.43 to 1.83 ms discarded, so no
difference above the noise. Not measured: a full scene, other cards, Direct3D,
Metal, and phones, whose tiled GPUs are where storing depth could cost.

## The trail beside a vehicle: expect it, it is the original's rule

With the depth kept, the blur trail beside a vehicle in a turn can show more
than before. It is not masked here: the original's blur makes it too.

- **Original**: the composite reads the depth once, at the pixel it blurs, and
  a marked (moving) pixel there is not blurred. The samples along the move are
  then added with no test of depth or mark where they land, so beside a
  vehicle they take its colour. `PgToneMappingFP` in `shaders.bin`: the depth
  read at file offset 0xCEB60, the mark at 0xCEB84 to 0xCEBD8, the samples at
  0xCEC14 and 0xCEC38. **Recovered data**, decoded twice, by the study of
  issue 1732 and again for this change. Ours does the same
  (`motion_blurred`, `gpu/post.rs`). How strong the original's trail looks
  was not compared.
- **Why it can grow**: the far focus laid 60 % of an unblurred soft copy over
  the trail.
- **How much is not settled.** The study of issue 1732 measured about 5 times
  the strength in a turn at 15 m/s and 1 rad/s, and about 11 times where a
  picture covers two steps. A scene rebuilt for this change from its
  description (1920 x 1080, blur 0.25, a box car on a plain floor, camera 8 m
  back, two car colours of one brightness) did **not** give that: over the
  standing car's, 64 with the depth discarded and 62 with it kept, and 138
  and 191 (1.4 times) with two steps. The study's probe is gone, so why they
  differ is not known. Neither is a picture of the game.
- **To turn it off**: `motion_blur = false` under `[window]` in the settings
  (ours). That turns the whole motion blur off, not the trail alone.

## Tests

`the_finishing_pass_reads_the_frames_depth` (`m2-render`, `tests/gpu.rs`): the
four kinds of frame above. Each of the three effects fails it with the depth
discarded. Without a GPU it skips.

## Still to check in play

Default settings, by day in Maracaibo near x 2650 z 1150, old and new build
from the same spot:

1. Stand facing a slanted roof edge or sign 10 to 20 m away with sky behind
   it: smoother steps along the edge, and a sharper surface. Far hills stay
   soft.
2. Drive fast along a street and look sideways: lamp posts and walls close by
   smear along the move, far buildings do not. The old build smears neither.
3. Turn hard in a jeep at speed: a smear of its colour beside it, perhaps
   stronger than before and most on slow frames, is expected and not a fault.
   With `motion_blur = false` under `[window]` it is gone. Anything still
   wrong then is something else (see
   [turning-vehicle-jitter.md](turning-vehicle-jitter.md)).
4. The frame rate, above all on Android.
