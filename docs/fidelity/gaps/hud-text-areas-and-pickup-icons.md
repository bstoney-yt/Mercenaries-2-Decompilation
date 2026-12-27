# U: HUD texts overlap, pickup icons show through walls (issue 1548)

Visual discrepancy, P3. Seen in the playtest of 2026-12-16 (build
`d6f4ca73`, 2560x1440). "Saving" was our mistake and is fixed.
Where the subtitles go is settled since, in
[subtitle-place.md](subtitle-place.md): main agrees. The pickup icons follow
the 360's rule as far as it is mapped. Nothing drawn is changed here. Not play
checked.

[hud.md](../hud.md) and [hud-markers.md](../hud-markers.md) say who draws
these (the scripts the texts, the engine the icons). Neither gives a place for
"Saving" or the subtitles, or says anything of walls. `docs/coverage.md` lists
footage and play checks as left for the HUD.

## "Saving" over the objective box: fixed before (PR 1592, `f2f3965e`)

1. **Original**: 360 code: a widget corrects itself for the screen by its own
   anchors whenever its box is set (`0x8238F9F8`, `0x8238F8C0`, into
   `0x82390550`), the left and top unless told otherwise. The scripts place
   "Saving" at 128, 68 of 640 x 480.
2. **Ours**: `Screen::correction` (`gui_runtime.rs`) does the same since that
   PR. "Saving" then starts at 256 of 1280 and the objective box at 396;
   before, it was centred, at 352.
3. **Verification**: `saving_ends_left_of_where_the_objective_box_starts` and
   `anchors_come_as_numbers_and_uncorrected_widgets_keep_to_theirs`
   (`gui_runtime.rs`, made-up widgets). "Saving"'s width there is assumed.
   With the game's files: the ignored
   `the_save_icon_shows_with_its_skull_clear_of_the_objective_box`, which
   measures the skull only.

## Subtitles at the left, over the car and prompts: settled

See [subtitle-place.md](subtitle-place.md), with its play check: at 16:9 the
original starts them at 31.5% of the width, right below the use prompt, and so
does main. Nothing drawn is changed.

The movies' subtitles are other widgets (`subtitles.rs`) and not part of this.

## Pickup icons through the tank and walls: unchanged

1. **Original**: 360 code: the queue (`Hud_BuildPickupIcons` `0x82378890`)
   goes by distance and has no wall test (a read reported in the issue). The
   renderer (`Hud_DrawIcons` `0x82375590`), in the 2D pass, draws an icon whose
   projected point is within -1..1, faded by its distance from the camera.
   **Unknown**: whether its draw state tests depth.
2. **Ours**: the same (`ui.rs`, `icon_shown`), drawn over the finished
   picture. The entrance icons share it.
3. **Difference**: none shown. Hiding them would be invented.
4. **Verification**:
   `a_pickups_icon_shows_by_its_reach_and_its_place_on_the_screen` (`ui.rs`).
5. **Next step**: read the depth state `0x82375590` draws with, or look at a
   pickup behind a wall in Xenia.

**Notes that disagree**: hud-markers.md gives the reach by which pickups are
queued as 20 m from a player (100 m through the binoculars), and so does the
issue. The port queues all within 100 m of her, citing the same function
(`pickup_marker.rs`), and applies the 20 m from the camera as it draws. Which
read is right is not settled, so it stays.

## Play check

16:9, screenshots (the subtitles' own check is in
[subtitle-place.md](subtitle-place.md)):

- Save with an objective box shown: "Saving" stays clear of it.
- Stand within 20 m of a pickup behind a wall: its icon shows, as now.
