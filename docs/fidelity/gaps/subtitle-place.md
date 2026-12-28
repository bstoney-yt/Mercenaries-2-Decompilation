# Where subtitles and the prompt above them go (issue 1548)

Visual question, P3, **settled by code and data; the port agrees, nothing
drawn is changed**. It closes what
[hud-text-areas-and-pickup-icons.md](hud-text-areas-and-pickup-icons.md) left
open. No 360 picture was measured, and it is not play checked.

1. **Original**:
   - Recovered data (the HUD layout script, 640 x 480 virtual screen). The
     subtitle's box is 164, 368 to 464, 438, anchored at the middle and the
     bottom. The box inside it that holds the lines is the same, anchored at
     the middle. The use prompt's box is 176, 344 to 446, 368, anchored at the
     middle and the bottom, with its centred text in 344 to 360. So the
     subtitles lie right below the prompt, not over it. No script read moves
     either for the other.
   - Recovered data (`MrxGuiTextBuffer`, `MrxSubtitle`). Lines start at the
     box's left edge and top and wrap at its width of 300. A message taller
     than the box is split into lines, and as many as fit are shown. As the
     first runs out it fades and all lines move up by its height, the first
     **out of the top of the box**, a new one in from below.
   - Recovered code. A box with a parent is corrected against the parent's box
     and the parent's corrected box, by its own anchors (`0x82390550`, the
     parent set by `0x823904E0`). `AddWidgetChild` (`0x8231E000`) corrects
     nothing, but the script activates each line after joining it to the
     buffer, and a text's first activation corrects it again: `0x82380448`
     calls `0x8238A660`, which jumps through slot +0x60 of the text's table.
     The table starts at `0x820DB208`, so the slot is at `0x820DB268`; it
     holds `0x82390550`. `SplitText` (`0x8231FF68`) copies the font, scale,
     anchors, box, justification, colour and viewport; the text buffer then
     sets the box itself, so a split line lands where a whole one does.
   - From these, at 16:9 a subtitle's left edge is at 403 of 1280, **31.5%**
     of the width, and it wraps by 853; the top is at 552 of 720. At 4:3 it is
     25.6%. The one PC frame (31.4%, `33871d31`) agrees; it is not a 360
     measurement.
   - Recovered code: a text line is its font's line height x scale x 2/3
     virtual units high (`0x8238A4A8`, constant `0x820F8C0C`).
2. **Ours**: `Screen::correction` (`crates/m2-game/src/gui_runtime.rs`) gives
   a child its parent's correction. Measured 2026-12-27 by a throwaway program
   that ran the 360 disc's own HUD scripts, layout and fonts in the port's GUI
   with made-up text:

   | At 1280 x 720 | Left, right | Top, bottom of the lines |
   |---|---|---|
   | Prompt | 420, 824 | 516, 555 (its text box ends at 540) |
   | Subtitle, one line | 403, 853 | 552, 586 |
   | Subtitle, three lines | 403, 853 | 552, 654 |
   | A split one, three lines shown | 403, 853 | 552, 654 |
   | Its first line leaving, at 20% opacity | 403, 853 | 537, 571 |

3. **Difference**: none found in the place. **Overlaps the original's own data
   gives**, which the port shows as well:
   - the prompt's line is 3 of 720 lower than the subtitle's top, counted in
     whole font lines (the letters may still be clear of each other);
   - the first line of a long subtitle fades out while it moves up into the
     prompt;
   - the mission message's picture is laid out at 192, 276 to 448, 404, and a
     subtitle begins at 368. Whether both are ever up together was not
     followed;
   - at **4:3 only**, the vehicle's name (next table).

   The other HUD texts, by their boxes in the same layout script (recovered
   data), against the subtitle's 164, 368 to 464, 438. Compared as boxes. The
   vehicle's name is pinned by a test on made-up widgets with these boxes; for
   the rest the correction was worked out by hand. Unlike the prompt, none of
   them was run from the disc's own scripts:

   | Text | Box, anchors of its group | Against the subtitle |
   |---|---|---|
   | `Vehicle Name` | 90, 360 to 184, 376, left bottom | **4:3: overlaps** by 20 across and 8 down. 16:9: clear, it runs from 141 to 282 of 1280 and the subtitle starts at 403 |
   | `MessageBox` | 160, 30 to 460, 104, middle top | clear, far above |
   | `Tutorial Text` | 385, 240 to 585, 300, right bottom | clear, above |
   | Radar's `Map Label` | 484, 304 to 586, 320, right bottom | clear, above; the radar's own box, from 460, 300 to 586, 436, shares 4 across at 4:3 |
   | Health `Counter` | 111, 403 to 141, 421, left bottom | clear, left |
   | Support menu's texts | within 107, 258 to 250, 304, left top | clear, above |
   | Faction `Timer` and `mood` | 463, 179 to 548, 195, middle | clear, above |
   | Money, fuel and their reasons | within 65, 97 to 334, 172, left top | clear, above |
   | Ammunition, weapon name, explosives | above 104 | clear, above |
   | Objective tray | 464, 112 to 584, 148, right top | clear by the box; its texts are made by `MrxGuiHudObjectiveTray` and their size was not followed |

   The name shows in a vehicle, which is the player's case. Its group, `Vehicle
   Display`, is 12, 280 to 212, 390 and anchored at the left, so at 1280 x 720
   it and its children move right by 6 (12 x 2 less 12 x 1.5). The name is one
   line, left-aligned and not wrapped, so a long one runs past its box: at 16:9
   it would have to be 262 of 1280 wide, against a box of 141, to reach a
   subtitle. No real name was measured. **Not compared**: texts whose place the
   calling script gives or animates (the mission message's, the event and text
   fanfares, the "classy" text over the whole screen) and the Flash movies.

   The box is low in the middle, where the player's car also is. No rule that
   moves it for a car was found in the scripts read.
4. **Correction**: none. Moving either text would be invented.
5. **Verification**: `a_subtitle_starts_in_the_middle_box_below_the_prompt`
   (`gui_runtime.rs`): the layout's boxes and the scripts' order of calls, on
   made-up widgets, a split line included.
   `the_vehicle_name_meets_a_subtitle_at_4_3_not_16_9` (same file): the name's box
   and the subtitle's at 16:9 and 4:3. Both guard what already held.
6. **Left**:
   - a 360 frame (Xenia) of a subtitle, to confirm 403 of 1280;
   - ours leaves out the box, anchors and viewport `SplitText` copies. No
     effect on subtitles. A scrolling text pane of the front end
     (`shell_9ba55054`) sets only the corner of its split lines, so there the
     width would be the copied one: not checked in the port.

## Play check

Subtitles on, 16:9. Get into a car, drive during talk, and take a screenshot
with a subtitle up, one with a use prompt up as well, and one just after
getting in, while the vehicle's name shows at the lower left. The subtitle should
start at about 31.5% of the width (806 of 2560) and 77% of the height, with
the prompt just above it. A start at about 26% would be wrong. Keep the lines
`subtitle ...: put up` of the console log, and `hud call
SubtitleBuffer.AddMessage` of the HUD log, with their times.
