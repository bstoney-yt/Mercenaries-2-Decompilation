# Huge flat leaves over the camera in the jungle (#1554)

P2, open until played. Seen in play on 2026-12-16, several times, and once a
truck's cab looked full of branches. No place, screenshot or log was kept
with the report. Plants passing through the jeep are #1052 and not looked at
here.

**The 360 does not fade plants near the camera.** Its trees, stand-ins and
scrub have no such rule (1, below), so none was added. Three faults of ours
that put too many, or flat, leaves near the camera were found and corrected
from its code (2). Which one was seen on December 16 is not shown: that needs
a replay (5).

This note replaces what [GAPS.md](../GAPS.md) says under "Tree cells".

## 1. Original

Read on 2026-12-27 from the 360 program, its shaders and its archives.

| Behaviour | The 360 | Evidence |
|---|---|---|
| A model near the camera | its view fade is held to 0..1 and is 1 from the fade distance in to the eye; no term for being near | Recovered code, `ModelRenderable_ViewFade` 0x821C7F88, `Renderable_LodFade` 0x821C0960 |
| A tree's flat stand-in near the camera | only the opacity worked out on the CPU; its shaders have no term for being near | Recovered code, `Trees_CellFade` 0x821EF2C0; `PgBillboardTreeVP`, `PgBillboardTreeVP_fade`, `PgBillboardTreeFP`, `PgBillboardTreeFP_fade` in `shaders.bin` |
| Scrub near the camera | whole from its first fade distance in to the eye | Recovered code, 0x821F8460, 0x821F8878 ([notes](../renderer-water-trees-terrain-and-ui.md)) |
| A stand-in's size and turn | the species' part rects in metres, upright, turned about the vertical to the eye | Recovered code, `PgBillboardTreeVP` |
| What has a fade distance | **each tree**, not a cell of trees: 0x821EFF60 makes a record with the tree's own object, and 0x821F0938 measures to that object's place. The names `Trees_...Cell` mislead | Recovered code (0x821EFF60 read by position in a listing with gaps) |
| A tree coming in | when its model is there: fade distance 0.75 x its distance, then 1% more a frame to its set's own. So its model shows after 29 frames and its stand-in is gone after 58, however near it is | Recovered code, 0x821F0938 |
| While its model is not there | the stand-in is kept: only then is its bit (2 of the tree's 4) cleared, and the opacity list joined | Recovered code, 0x821F0938. That bit 2 is what the stand-ins' own pass tests is Inferred: every tree's code in the archive is 2, and the test itself (0x821ED358) is vector code not read |
| A tree brought down | health 0 sets bit 4: its stand-in goes, and is not given back when its object is let go | Recovered code, 0x821F1038, 0x821F0938, 0x821F0D30 |
| Still and swaying leaves | binding hides the swaying set; it shows, in place of the still one, only while a push reaches the plant | Recovered code, `WindTrack_BindBones` 0x82414218, `WindTrack_Update` 0x82414440 |
| Which trees have both sets | all 30 species: each one's template has a `BoneCtrlWind` record, and its model both sets, over much the same box. No model has both sets and no record | Recovered data, `vz.wad` |
| How many come in | up to 30 trees a frame, from up to 6 species in turn; 2,000 at once | Recovered code, `Trees_FrameUpdate` 0x821F1EC8, 0x821EFF60 (the 2,000 read by position in a listing with gaps) |
| Particles | fade out from 2.25 to 1.25 m in front of the camera while `Graphics.Effect.CameraFade` is on | Recovered code, 0x821E3440, 0x8231A488 (`crates/m2-game/src/script_effects.rs`) |
| Near plane and clearance | 0.2 to 1 m; the clearance sets no layer mask, so leaves stop the camera (that its cast meets them is Inferred) | Recovered code, 0x824BDE40, 0x82168828 ([camera.md](../camera.md)); ported |

## 2. What differed, and is corrected

- **Both sets of leaves were drawn on every tree of the island.** Only the
  state layers' props hid the swaying set. A jungle tree had its leaves
  twice over, the second set frozen in its bind pose. Now hidden as the
  model comes up (`CpuModel::wind_rest`, `crates/m2-engine/src/model.rs`;
  `World::receive`, `crates/m2-engine/src/stream.rs`), standing, knocked
  loose or wrecked.
- **Trees near the camera could stay flat for seconds, or for good.** The
  port kept one fade distance for each 200 m bucket, from the camera's
  distance to the bucket's middle. A camera near a middle as the first tree
  came in had flat stand-ins all round it: from 1.5 m, 492 frames; from 0,
  always. Now one a tree (`World::tree_fades`). This came on December 17
  (`afad56cf`), so it is not what was reported.
- **A felled tree could be flat again.** With its model not loaded, or from
  past its fade distance, its whole stand-in stood up. Now it has none.

A tree standing at rest past all this draws as before: same distances, same
opacities.

## 3. Still different, not changed

- **A near tree whose model is not in is a stand-in, whole.** The 360 does
  the same (Inferred, as above), so it stays. Ours may last longer: how long
  either takes to load is not measured. The 360 asks for a tree's object only
  from its set's distance in.
- **The set's distance.** The 360 multiplies the tree table's figure by 0.75
  as it loads (`Trees_BuildSet` 0x821EE328): a 200 m species goes flat at
  150 m, its stand-in starting at 112.5 m. Ours uses 200 and 150. Not
  changed here: it alters distant trees, not near ones.
- **Pushed trees of the island** keep the still set. The 360 shows the
  swaying one while a push reaches them, as our props do.
- **The growth** is 1% a frame at the port's frame rate, as before.
- **The stand-in's picture.** The 360 picks it from several views round the
  tree (4 x 2 for most species) by the camera's bearing; ours is one.
- On a camera cut to trees not yet in reach, they are flat for 29 frames.
  By its code so are the 360's; the port used to skip this.

## 4. Likely cause of the report

Not known. Before the correction every jungle tree near a truck had two sets
of leaves, which fits a cab full of branches. A stand-in whose model was
still loading fits a huge flat leaf best. Both are fits, not evidence.

## 5. What would settle it

Play: walk, then drive, through thick jungle for some minutes, also straight
after loading a save there; stop with leaves by the camera; fell a tree and
drive off and back. When a large flat leaf covers the view, stay three
seconds, take a screenshot and keep the log. The lines start with
`foliage close:`

- `tree stand-in ... its model ... is loading` (or `not asked for`,
  `failed to load`): the first item of 3. Then compare the loading times.
- `tree stand-in ... is loaded, its fade distance 12 m now of 200 m`: it is
  coming in; it should be gone within 58 frames.
- `model ... of placed object ...`: a tree's own leaves, one set. That the
  camera can stand in them is as the 360 has it.
- `ground scatter ... at scale ...`: grass or a bush, its size and scale.

A line alone is not a fault, and none at that moment rules nothing out: a
thing is named once in 30 seconds, three of a kind at most, looked for every
2 seconds, and particles, merged batches, trees knocked loose and vehicles'
own parts are never named. What the log calls large (twice as wide or high
as it is far off) and these numbers are invented.

A picture of the same spot in the 360 game would show how leafy its trees
are close by.

## 6. Tests (made-up data)

`a_plant_at_rest_hides_its_swaying_leaves_alone`,
`an_island_trees_swaying_leaves_are_not_drawn_at_rest`,
`a_trees_fade_grows_in_from_three_quarters_of_its_distance`,
`a_tree_by_the_eye_gives_up_its_stand_in_in_its_own_time`,
`a_tree_brought_down_has_no_stand_in`, and the log's own.
