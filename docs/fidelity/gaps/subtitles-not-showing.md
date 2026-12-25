# U: Subtitles turned on did not show (reported 2026-12-24)

Functional bug, P2.

1. **Original**: a new profile has subtitles on only in Russian (360 code,
   `0x8239B028`, language 8). The pause menu's option is `videoSubtitles`
   (+0x14 of the options block, setter `0x8239B3C0`), applied at once
   (`0x8239E338`). Voice lines the voice manager starts put their text up
   (`0x822782D8`, `0x822787B8`). Movies show theirs as `MrxGuiCinematic`
   times them (from the scripts). How the PC menu hands the engine its
   Subtitles row: Unknown.
2. **Ours, before**:
   - The pause menu's choice was taken only from what the movie reports,
     and it never reports this row.
   - `flow.rs` took the option when the front end was built, so movies
     ignored a later change.
   - `ui.rs` told the HUD's scripts the pause menu's last copy, or (never
     opened) the default, not the settings file's.
3. **Difference**: subtitles turned on stay off. Earlier builds showed them
   because the default was on until commit `0b1e6e34` (2026-11-13).
4. **Likely cause**: as above.
5. **Evidence available**: a play session's HUD log (not in the
   repository). The movie's `applyChanges` traces `old:`/`new:` for each
   variable it compares, at all 8 menu set-ups: autosave, tutorials,
   rumble, invert, the volumes, `videoModeVar` and others, and no subtitle
   variable. The same log shows the Game page opened, three downs
   (Subtitles), Left, and nothing reported.
6. **Correction**: the engine reads the Subtitles row's two boxes while the
   row is highlighted (`prompt_row::subtitles_shown`) and keeps a change at
   once. **Invented**: not waiting for Accept. `Flow` and the HUD get each
   kept setting.
7. **Verification**: `the_subtitles_row_is_read_and_kept`
   (`prompt_row.rs`, a made-up movie with the row's names and labels),
   `a_movies_subtitles_follow_the_option_as_changed_after_start`
   (`flow.rs`), `the_huds_options_are_the_settings_with_the_menu_down`
   (`ui.rs`). Not checked without game files: the real movie's row and box
   labels (the ignored `the_row_sits_in_the_game_options_page_as_its_own`
   now reads it); the HUD's drawing of a line; a movie's subtitles on
   screen.
8. **Risk**: a row whose boxes did not show the setting it was given would
   have what they show kept, once highlighted.

**Still open**:

- The front end's Game screen is another movie, kept from what it reports
  on Accept. Whether that includes subtitles is not checked: no log has a
  visit to it.
- Closing the pause menu with Escape, Start or B still drops the other
  settings changed and not accepted.
- The characters' own remarks (chatter, `voice: Chris says line ...` in the
  log) are played without subtitles. Whether the 360 subtitles them is
  Unknown.
