# Shadows near the player came and went as the camera moved

Visual discrepancy, playtest item 35. A building, tree or fence that left the
screen took its shadow with it, though the shadow still lay in view.

**Cause (ours).** `World::draw` (`stream.rs`), `Props::draw` and
`Props::linked_weapons` (`props.rs`) queued only what the camera's sides
contain. The shadow maps are drawn from the same queue, so what stood just out
of view was never drawn into them. That this is all the playtest saw is
Inferred: the game was not run.

## What the original does

Addresses are in the Xbox 360 program.

| What | Evidence |
|---|---|
| Each frame gathers what is seen and what casts separately. The second list alone is drawn into the four shadow maps | Recovered code: 0x821B6A98 (`CollectVisibleObjects`, then `CollectShadowCasters`), 0x821B8140 |
| Every model has two sets of bounds: its own, and one for its shadow. The second holds its box's eight corners and the same eight moved along the sunlight | Recovered code: `SpatialGrid_Place` 0x821C57A8 |
| How far they are moved: until the light has come down twice the model's radius, plus the model's height above a level 10 m under the ground below the camera | Recovered code: 0x821C57A8; the 10 m at 0x820BAEEC; the ground from a ray started at the camera each frame, 0x821C0150 |
| Those bounds are held against the camera's own four sides and its near side, and a far side where the shadows end | Recovered code: 0x82569110 builds it, 0x82568EA0 (sphere) and `View_ClassifyBox` 0x82568AC8 (the sixteen points) test it |
| **Grass and scrub cast no shadow**, in view or out | Recovered code: the entry the shadow pass calls (the third of each drawable's table, called at 0x821B8140) is a do-nothing function for `ScrubRend` (0x820CB9B0 names 0x8225E998), where the terrain's is `RenderShadow` (0x820CB600 names 0x821F56C8) |
| **The trees' far stand-ins cast only while the camera sees them** | Recovered code: `Trees_DrawPrep` 0x821EF1F0 picks the trees by the camera's own volume, and `Trees_DrawShadow` 0x821EF3E8 draws that same range |

## What was changed

- `m2_render::Casters` is that second test. A placed object, a prop or a
  mounted gun's weapon out of view is queued when its bounds, moved along the
  sunlight as above, reach the view. The renderer already kept such a draw to
  the shadow maps alone.
- Nothing that was drawn is left out now, and no distance was changed.
- Scrub and the trees' stand-ins are left as they were: see the last two rows.

## Ours, or not established

- **Ours:** a sphere and its sweep stand in for the box and its sixteen
  corners. It takes the same models and a few more.
- **Ours:** the ground below the camera is the terrain's height there, or the
  sea's level where none is loaded. What the original's ray can strike, and
  what it takes with no hit, was not followed.
- **Ours:** the shadows end where our lighting says (`shadow_distance`).

## Still different, not changed

- Ours lets grass and scrub in view cast shadows; the original's cast none.
  Taking them away would change how the ground looks everywhere, which this
  item did not ask for.
- A tree changing between its model and its stand-in casts by its stand-in in
  the original, in view or not (`Trees_DrawCell` 0x821EF8F0). Ours casts by the
  model then.

## Cost

Measured without a window on an RTX A2000 at 1920 x 1080, release build, in a
**made-up town** of evenly strewn blocks and props (no game content), the
camera turning once round. Two runs of two rounds each:

| Sun | Draws into the four shadow maps | Shadow stage on the graphics card |
|---|---|---|
| High (falling 1 m for each 1.08 m along) | 1433, now 1536 (+7 %) | 0.52 to 0.60 ms, now 0.56 to 0.58: no difference to tell |
| Low (falling 0.25 m for each 1.08 m along) | 1534, now 1985 (+29 %) | 0.52 to 0.54 ms, now 0.73 to 0.76: about 0.2 ms more |

The other passes draw the same (1597 draws into the world, before and after).
No difference in processor time stood out from the runs' own spread (0.9 to
2.1 ms a frame; one first round took 7.7). The game itself was not measured:
its streets hold more and heavier models, laid out differently, so its
milliseconds and shares will be others. `casters_cost_at_1080p` (`crates/m2-render/tests/gpu.rs`)
measures it again.

`M2_UNSEEN_CASTERS=off` puts the old behaviour back, to compare in play. The
log's `pace:` line has the shadow stage's time and draws.

## Verification

- `what_is_out_of_view_casts_into_it_down_the_sunlight`,
  `a_shadow_is_followed_to_under_the_ground` and
  `nothing_casts_past_the_shadows_or_without_them`
  (`crates/m2-render/src/frustum.rs`).
- On a graphics card, `turning_past_what_casts_into_view_keeps_its_shadow`
  (`crates/m2-render/tests/gpu.rs`): in 36 views round a circle the picture is
  the same to the byte as with everything drawn.
- `an_object_beside_the_view_is_drawn_for_its_shadow`
  (`crates/m2-engine/src/stream.rs`).
- `an_emplaced_gun_carries_its_weapons_model` (`crates/m2-alpha/src/props.rs`)
  and `what_is_beside_the_view_is_drawn_for_its_shadow`
  (`crates/m2-alpha/src/scene.rs`).
- In the game, `--unseen-shadow-check` (with `--spawn 2620,1503`, a city
  pavement): looking 16 ways, no shadow is missing against everything drawn,
  where only what is seen would lose some. Not run yet: this machine has no
  game installed. A tall thing whose shadow falls on ground more than 10 m
  under her would count as missing though the original leaves it out too.

## Play check

In sun, stand near buildings and trees and turn the camera slowly. Their
shadows on the ground should stay until they leave the screen themselves. Then
drive a lit road and watch the shadows at the screen's edges. Compare the frame
rate in the city with and without `M2_UNSEEN_CASTERS=off`.
