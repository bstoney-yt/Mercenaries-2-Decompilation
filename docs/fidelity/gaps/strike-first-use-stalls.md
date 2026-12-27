# What an air strike builds on first use (#1759)

Follows [city-frame-rate.md](city-frame-rate.md). One stall inside the frame
was shown by measurement and moved to before play. The player's stutters
during bombing were **not reproduced**, so this is not known to be their
cause: it can only happen where the graphics driver has not built the
pipelines before.

1. **Original**: the particle renderer gets its shaders as it is made, not
   at the first particle: the effects manager's load (`EffectsMgr_Load`
   0x821D89C8) makes it (`FxRenderer_Create` 0x821E2F00), which loads them
   (`FxRenderer_LoadShaders` 0x821E3AC8) (recovered code). They come
   precompiled, in `shaders.bin` (`Shaders_LoadAll` 0x8256FA68,
   [notes](../engine-memory-shaders-and-file-cache.md)). The manager's load is
   called through a table and its caller is not traced: that it runs before
   play is **Inferred**. The 360 has no pipelines to build, so how the port
   builds them is **Invented**.
2. **Ours, before**: a pipeline was built by the first draw that needed it,
   unless a list from an earlier run named it (`warmup.rs`). A first run has
   no list, so its first smoke and its first glow (fire, flashes, sparks)
   were built inside the frame that drew them.
3. **Difference**: a stall on that frame. Measured, below.
4. **Likely cause of the reported stutters**: **Unknown**.
5. **Evidence**: the timings below.
6. **Correction**: the particles' two draw pipelines (each with its glow
   layer's twin) are built ahead on every run, list or not
   (`warmup::ahead`, `particles::pipelines`): offscreen before the first
   frame, in a window under the start or loading screens. The time is spent
   there instead, so a first run may load that much longer. What is drawn is
   the same.
7. **Verification**: `a_first_runs_first_explosion_builds_no_pipeline` draws
   one smoke and one glow particle on the GPU with no list (before: the two
   draws built 4 pipelines; after: 0; skipped where there is no GPU), and
   `the_particles_pipelines_are_built_ahead_with_or_without_a_list`.
8. **Risk**: none seen for the picture. A changed particle material or vertex
   layout is followed, since the draws and the list are made from the same
   functions.

## Measured (synthetic, 2026-12-27)

Not frame rates, and not from play: a throwaway program (not kept) timed
single calls on the development machine, release build, Vulkan.

Building the particles' pipelines, milliseconds:

| | smoke | glow |
|---|---|---|
| RTX A2000, the driver's first time (nothing built before it) | 1,956 | 758 |
| Quadro P2000, the driver's first time (a model's pipeline already built) | 1,273 | 633 |
| Either card, once the driver had them on disk | 14 to 24 | 6 to 11 |

One first time for each card: the driver keeps what it built, so it can't be
repeated as it was. Six more builds with a made-up vertex layout, each new to
that card, took 12 to 110 (smoke) and 6 to 72 (glow): the first time is the
slow one, and how slow varies.

## Looked at and left

- **Decals' pipeline**: 5 to 9 ms, and a blast makes no decal here.
- **Collision meshes built in the step.** A prop that loses some of its parts
  gets a new mesh of the rest (`ModelParts::collision`), and one that is not
  a building gets its own split on first use (`Physics::add_static_as`).
  `CollisionShape::mesh` on made-up boxes took 0.08 ms for 120 triangles, 0.6
  for 600, 2.4 for 2,400, 12 for 12,000 and 32 for 24,000 (median of 15).
  The `PHY2` meshes average about 665 triangles a model (1,040,652 over the
  1,564 models with a `PHY2`, `m2-assets` `physics.rs`), so one is cheap; how many a strike
  rebuilds in one step, and how large they are, is **Unknown**. Not changed.
- **Pieces thrown.** 400 loose pieces over 3,000 fixed bodies: 0.9 ms to add,
  5.4 ms for the worst step of 180, 2.1 median. The 360 spreads a death's
  pieces over five frames ([debris.md](../debris.md)); the port does not. The
  numbers do not show that to be a stall.
- **Models, textures and sounds of a strike** are read and decoded on other
  threads (`props.rs` `Loaders`, `scene.rs` `load_chunk_model`, `sound.rs`
  `ask_key`). Models go up to the GPU inside the frame, to a budget of 4 ms
  but at least one: not measured, it needs the game's PC files.
- **A new vehicle model's nodes and load bed** are read from the archive
  inside the step the first time one comes (`Game::look_up_beds`), so
  traffic may do it while driving. Not part of a strike and not measured.
- **The game's own models' pipelines** on a first run are still built as
  drawn: their vertex layouts are known only once they load.

## Play check

On full power, drive through the city, call a bombing strike, and keep:

- every `hitch:` line, with the `strike:` and `draw: pipelines` times in it;
- the `pace:` lines around the strike;
- every `pipelines:` line. One in play, `pipelines: +N (total M) in X ms`,
  names a stall of this kind; `no list at` says it was a first run.

For the first-run case, move `pipelines.txt` out of the settings' folder
first. The driver keeps its own copy, so the full stall shows only after a
new driver or on a machine that has not run the game.
