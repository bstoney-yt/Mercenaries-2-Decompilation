# City frame rate and stutters during bombing (#1759)

What the port draws and steps in the city against the mapped notes, and
what was changed. No frame rate was measured for this change: it was made
without the game's data. The numbers from play are the December 24 build's
(about 5,200 draws, 27 to 43 ms of GPU time and 47 to 63 vehicles a frame,
on a laptop holding its graphics chip to about half power), so they are not
the build's normal speed.

## Changed

- **Drawing what the view can't see.** The 360 draws a model by its LOD,
  the view's frustum and its fade ([lod.md](../lod.md), "The port today";
  `ModelRenderable_ViewFade` 0x821C7F88 keeps the clip records). The port
  tested placed objects and props against the frustum, but not the ground
  cells and low-resolution tiles (`stream.rs` `World::draw`), the vehicles
  and their mounted weapons, loose pieces or chunks (`scene.rs`
  `Scene::draw`). Those went through the depth, world and glow passes from
  behind the camera too. `m2-render` now leaves a draw out of those passes
  when the sphere round its mesh is outside the view's four sides. It still
  casts shadows, since what stands outside the view can shade what is in it.
  Skinned meshes (people) and instanced ones are always drawn: a skinned
  mesh goes where its bones do, and the scatter is tested where it is
  chosen. `M2_VIEW_CULL=off` puts the old behaviour back, to compare.

## The same as the 360

- **Shadow passes.** All four maps are drawn every frame, each caster into
  every map its sphere reaches (0x821B6A98, 0x82568EA0, 0x821B8140). Left.
- **Road traffic.** The number out is the zone's, doubled in the dense mode
  while she is in a vehicle and no pursuit is on, at most 10 more a frame
  (0x82266090, `road_population::wanted`). No excess was found in the code.
  The 47 to 63 vehicles of the play log count parked, scripted and wrecked
  ones too, so they do not show one either. The log now tells them apart.

## Still different, not changed

- **Levels of detail.** The 360 picks each model's LOD by depth
  (`Model_LodForDistance` 0x821C2048). The port uploads and draws only the
  finest one at every distance (`CpuModel::build`). It is the likeliest
  extra vertex work left, in the world and shadow passes alike (Inferred;
  not measured). It needs every level loaded and changes which mesh shows,
  so it is its own piece of work ([lod.md](../lod.md), checklist 1 to 3).
- **Chunks all at once.** The 360 spreads the pieces of a death over five
  frames, through a queue of 40 ([debris.md](../debris.md)). The port makes
  them in one step. Whether that costs a stutter is unknown.
- **A strike's blast in one step.** Harm, throwing loose and wearing down
  all run in the step the bomb goes off. The notes do not show the 360
  spreading these, so nothing was spread. The cause of the stutters is
  **Unknown**.

## What the next play log says

Every 30 s, the `pace:` line has the GPU's milliseconds in each stage with
the slowest frame's, the CPU's encoding each, the draws and triangles of
each pass, and the vehicles by kind. A `hitch:` line is logged for a frame
over 100 ms, or over 50 ms and half as long again as frames lately take. It
has the spans (`strike: ...` for a bomb, `present: window wait` for a frame
waiting on the GPU or vsync), what no span covers, the passes' draws, and
the newest GPU times read back, which are a few frames older than the hitch.

## Play check

On full power, drive through the city, stand still in it, then call a
bombing strike. Note the frame rate and keep the `pace:` and `hitch:` lines.
Then repeat the same view with `M2_VIEW_CULL=off`.
