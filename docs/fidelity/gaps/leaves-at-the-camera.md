# Huge flat leaves over the camera in the jungle (#1554)

Unknown pending investigation · P2. Seen in play on 2026-12-16, several
times, and once a truck's cab looked full of branches. No place, screenshot
or log was kept with the report. Plants passing through the jeep are #1052
and not looked at here.

**The cause cannot be settled without the game's data or a play log.**
Nothing drawn is changed. A log line now names foliage drawn large close to
the camera, and three places where the port differs, or may differ, from the
360 are listed below.

## 1. Original

From our notes; the 360 program was not read again for this. No note
describes a fade of leaves *near* the camera, for trees or scrub. That none
is noted does not show that there is none.

| Behaviour | The 360 | Evidence |
|---|---|---|
| Tree billboards: where drawn | from 0.75 x the fade distance outward, opacity (d - start) / (fade - start), at most 1 | Recovered code, `Trees_CellFade` 0x821EF2C0 |
| A tree cell's fade distance | starts at 0.75 x the eye's distance to the cell as it comes in, grows 1% a frame to the trees' own | Recovered code, `Trees_UpdateVisible` 0x821F0938 |
| What stands near while a cell's models load | Unknown (`Trees_CellReady` 0x821F1038 and `Trees_QueueCell` 0x821F11A0 are named only) | none |
| Whether "distance to the cell" is to its middle or its box | Unknown | none |
| Billboard size | the species' part rects and crown card, in metres | Recovered data, `crates/m2-assets/src/tree.rs`; how `PgBillboardTreeVP` uses its `gBillboardData` is not read |
| Billboards turning to the camera | Unknown; the port's turn about the vertical is Inferred (`FarTree`, `crates/m2-engine/src/world.rs`) | none |
| Scrub size | each instance's matrix, a turn and an even scale | Recovered data, `crates/m2-assets/src/scatter.rs` |
| Scrub with distance | whole, then gone by view depth at the mesh's first fade distance; the factor stays 1 from there in to the eye | Recovered code, 0x821F8460 and 0x821F8878, and read from the running game ([notes](../renderer-water-trees-terrain-and-ui.md)) |
| Leaves pushed by people, rotors, blasts | a plant with wind parts shows its still leaves at rest and its swaying ones only while pushed | Recovered code, `WindTrack_BindBones` 0x82414218, `WindTrack_Update` 0x82414440 |
| Particles, of any kind | while `Graphics.Effect.CameraFade` is on (as the image starts) they fade out from 2.25 to 1.25 m in front of the camera; off, only within the last 0.1 m. The hijack turns it off and on again | Recovered code, 0x821E3440 and 0x8231A488 (`crates/m2-game/src/script_effects.rs`); that the shader takes it as alpha is Inferred. Nothing about leaf particles as such is noted |
| The camera among leaves | its clearance query sets no layer mask, so leaves stop it | Recovered code, 0x82168828; that the cast meets them is Inferred |

The renderer notes list the shaders (`PgBillboardTreeVP/FP`, `PgScrubVP`)
and still have the tree cells' streaming budget (`Trees_FrameUpdate`) open.
`docs/coverage.md` counts the block 0x821B0000-0x821FFFFF as all cited;
cited is not read in full, as the Unknown rows show.

## 2. Ours, and where it differs

- **A. A tree whose model is not loaded is drawn as its stand-in, whole, at
  any distance** (`World::draw`, `crates/m2-engine/src/stream.rs`). The
  stand-in is a flat picture of the whole tree, turned to the eye, so from a
  few metres it covers the view. The same holds for a tree whose model failed
  to load, and for one already felled if its model is not loaded. It was so
  on December 16. Whether the 360 does the same while a cell loads is
  Unknown.
- **B. A cell coming in with the eye near its middle** starts with a fade
  distance near 0, and all its trees farther than that are stand-ins until it
  has grown: from 1.5 m to 200 m takes 492 frames, and from exactly 0 it
  never grows. The rule is the 360's, but the port uses its 200 m buckets as
  the cells and measures to their middle, which is the port's own. This came
  on December 17 (`afad56cf`), so it is not what was reported, but would look
  the same after a start or a jump into jungle.
- **C. The island's own trees and plants show both sets of leaves at rest.**
  Only the state layers' props hide the swaying set (`Wind`,
  `crates/m2-alpha/src/props.rs`); `World::draw` draws every piece of a
  standing model, and never swaps the sets as people pass. This differs from
  recovered code. It makes them leafier than they should be; that it makes a
  leaf huge is not shown.
- **The same as the notes:** the scrub's size and its far fade, the
  stand-ins' far fade, the particles' fade by `CameraFade` (so during a hijack
  a particle can stay whole to 0.1 m), the camera's clearance. The scrub
  has no fade near the eye in either. `CLUMP_RADIUS` (4 m) and the scatter
  reach (150 m) are the port's own limits for leaving it out of view.

## 3. Difference

As reported: large flat leaves over the view.

## 4. Likely cause

Not known. A fits best: it is flat, faces the camera, is far too large from
near by and passes as the model comes in. A stand-in's card through a truck
would also look like branches in the cab. That is a fit, not evidence. The
scrub's own meshes round a low camera, and C, are the others.

## 5. Evidence available

The report and synthetic tests. **Missing:** a log with the lines below, the
trees' and scrub's models and textures, and the 360's `Trees_CellReady`,
`Trees_DrawCell` 0x821EF8F0 and `Trees_CellBounds` 0x821EDC48.

## 6. Proposed correction

None until a line names what it was.

- For A: read what the 360 draws for a cell whose models are not in. If
  nothing near by, leave the stand-in out under 0.75 x the fade distance.
- For B: read what the distance to the cell is measured to.
- For C: hide the swaying set in `World::draw`, as the props do. The source
  is there already; it was left out because it is not shown to be this fault.

## 7. Verification

Tests of the log (synthetic): `foliage_large_at_the_camera_is_named_as_it_is_drawn`,
`scatter_large_at_the_camera_is_named`, `a_plant_large_at_the_camera_is_named`,
and those of `crates/m2-engine/src/close_foliage.rs`.

Play: drive, then walk, through thick jungle for some minutes, also straight
after loading a save there. When a large flat leaf covers the view, stay
three seconds, take a screenshot and keep the log. The lines start with
`foliage close:`

- `tree stand-in ... its model ... is loading` (or `not asked for`,
  `failed to load`): A.
- `tree stand-in ... is loaded, its fade distance 12 m now of 200 m`: B.
- `(felled)` after either: a tree already down.
- `model ... of placed object ..., it has still and swaying leaves, not
  swapped`: the tree's own model, with C. The log goes by the names of the
  model's nodes, not by the pieces drawn.
- `model ... of prop ..., its swaying leaves turned by a push of ...`: a
  mission's plant being pushed.
- `ground scatter ... at scale ...`: grass or a bush, its size and scale.

A line alone is not a fault: a bush the camera stands in is named too. What
counts is the line logged as the leaf is seen.

**No line at that moment does not show what the leaf was, nor rule out A, B
or C.** It can mean any of these:

- That very tree, plant or clump was named in the 30 seconds before: look
  back that far. It is not named again even if why it is drawn has changed.
- It came and went between two looks, 2 seconds apart, as when driving.
- There were more than three of its kind: the third line then ends
  `(and N more of this kind, not named)`.
- It was less than twice as large as it was far off, or more than 20 m off
  (that limit is not on stand-ins).
- It is something the log never names: particles, merged batches, trees and
  plants knocked loose or in pieces, plants neither labelled as trees nor
  having both sets of leaves, and vehicles' and people's own parts.

## 8. Risk

The log looks every 2 seconds, names at most three things of each kind each
time (nine lines), and the same one again after 30 seconds. In thick scrub
that is a steady run of lines. What it calls large, twice as wide or high as
it is far off, is invented, as are these numbers.
