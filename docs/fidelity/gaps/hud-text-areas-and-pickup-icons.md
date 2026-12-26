# U: HUD texts overlap, pickup icons show through walls (issue 1548)

Visual discrepancy, P3. Seen in the playtest of 2026-12-16 (build
`d6f4ca73`, 2560x1440). "Saving" was our mistake and is fixed.
Where main puts the subtitles is **not determined**. The pickup icons follow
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

## Subtitles at the left, over the car and prompts: not determined

1. **Original**: data: the HUD layout's `Subtitle Buffer` is at 164, 368 to
   464, 438 of 640 x 480: low in the middle, where a car also is. Commit
   `33871d31` says that PC and 360 footage of VzaCon001 has the lines
   left-aligned and wrapped in that box. Its only measurement is of a **PC**
   frame (`frames2/pc395`): a three-line one from 181 to 358 of a 576 wide
   picture, so its left edge at 31.4%. No 360 frame is measured, and the
   footage is not in the repository.
   **Inferred**, from that PC frame: the box is anchored at the middle, and the
   picture is 16:9.
2. **Ours**: the game's own scripts and layout place them, and neither was run
   here. By the port's placement, a line's left edge on a 16:9 screen is at:
   - 31.5% if it is a child of a box anchored at the middle;
   - 25.6% if it has no parent and no anchor. PR 1592, after that playtest,
     moved such widgets to the left. `SplitText` makes the lines of a long
     subtitle so, unless the scripts then give them a parent or an anchor.
     What the 360's (`0x8231FF68`) copies to them was not read.
3. **Difference**: **Unknown**. The first would agree with the PC frame, the
   second would be too far left. Which one a real line gets is not known.
   Also Unknown: whether the original keeps the prompts clear of the
   subtitles. No note has the prompt widget's box.
4. **Correction**: none until the play check below, or a read of the scripts
   (`MrxGuiTextBuffer`), says which it is.
5. **Verification**: none of real subtitles.
   `a_lines_left_edge_depends_on_its_parent` (`gui_runtime.rs`) checks the
   arithmetic of the two cases on made-up widgets.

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

Subtitles on, 16:9, screenshots:

- Drive during talk: a subtitle's left edge at about 31% of the width agrees
  with the PC frame; at about 26%, PR 1592 moved it and it needs a fix.
  Include a line long enough to split (over three lines), and a prompt up.
- Save with an objective box shown: "Saving" stays clear of it.
- Stand within 20 m of a pickup behind a wall: its icon shows, as now.
