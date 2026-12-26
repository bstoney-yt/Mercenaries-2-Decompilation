# The loading screen could wipe back before the scene was ready (issue 1547)

Visual discrepancy · P3 · changed in code, needs a play check. Reported from
the 2026-12-16 playtest: the HUD and a half-loaded world while the wipe moved,
and one loading of about 17 s.

1. **Original:**
   - **Recovered code** ([game-flow.md](../game-flow.md)): a load goes
     `Loading`, `WaitForPlayer`, `WaitForStreaming`, `InGame`, and two of
     these wait for streaming.
     - `Loading` 0x96FB0F27 (update 0x8220EAA0) shows the loading screen,
       after 2 s. It counts frames with the resource manager idle (nothing
       pending or in flight) and the scripts' imports idle, and after 10 asks
       for `WaitForPlayer` once the table at 0x836580DC holds fewer than 5
       records. No time limit is noted. Whether the 10 must be in a row is
       not recorded.
     - `WaitForStreaming` 0x7E289119 (update 0x8220F0D0) wants 10 frames
       counted, the resource manager's counters at 0 and that table empty, or
       30 s (0x82B7CBA4).
   - A third state, 0x6D19FA15 (update 0x8220FEC8), wants 10 quiet ticks **in
     a row**, a moved streaming focus among what breaks them
     ([streaming.md](../streaming.md#the-loading-wait-recovered-code)). It is
     no part of a load: only `Sys.FlushAssets` asks for it, which no shipped
     script calls.
   - **Recovered data:** the wipe, 60 frames each way (`Loading.wad`), and the
     scripts' `GlobalFadeFromBlack`, which asks the movie to `fadeOut`
     (`MrxGui`).
   - **Unknown:** whether anything holds the movie's wipe back once the
     scripts ask for it; whether the HUD shows through the wipe; what
     `Net.SetLoadingScreen` (0x8232DB28) does in single player.
   - No Xenia measurement or footage of this was found.
2. **Ours, before:** the wipe back began on the update after nothing asked for
   the screen (`loading.rs` `Cycle::update`), without a look at what loaded.
   The scripts' take-down logged "still loading" and wiped all the same
   (`mission.rs`, `Command::LoadingScreen`). The new game's cover counted
   `WaitForStreaming`'s 10 frames whether or not anything loaded (`cover.rs`).
3. **Difference:** the wipe could open on a place still coming in.
   **Left after this change:** game-flow.md says the port's load should follow
   `Loading` and `WaitForStreaming`, not the quiet-tick count. `Loading` is the
   nearest original rule for the count of 10 here, and the port differs from
   it. It wants the 10 in a row, starts over on a move, does not look at the
   scripts' imports or the table at 0x836580DC (what that holds is unknown),
   and gives up at a limit. The new game's cover, which was so before, also
   waits for her to stand and be placed, and has no `WaitForPlayer`.
4. **Likely cause of the report: not shown to be this.** The issue's own
   check, frame by frame, found "nothing loading" logged at all three times,
   and the third is a wipe closing. The HUD shows because the movie is a mask
   cut out over the finished picture. That is left as it is: nothing says
   what the original does. Nor is the 17 s made shorter; the log now says
   what it went on.
5. **Correction:**

   | Behavior | Level |
   |---|---|
   | The cover's `WaitForStreaming` also wants nothing loading, or 30 s | Recovered code (0x8220F0D0); that the 10 frames need not all be quiet is **inferred**, as `m2-game`'s `streamed_in` already has it |
   | The numbers 10 and 30 s | Recovered code (`Loading` 0x8220EAA0; `WaitForStreaming` 0x82B7CBA4) |
   | The 10 are in a row | **Inferred**: not recorded for `Loading`; so in 0x6D19FA15, which a load does not reach |
   | Using them to hold the movie's wipe back, whoever takes the screen down | **Inferred** |
   | "Nothing loading" is no island tile, vehicle, world piece or prop model near her left to load | **Inferred** (the 360 counts its manager's reads) |
   | A move of hers starts the count again, and it waits for streaming to run at the new place | the reset: **inferred**, from 0x6D19FA15 (0x8220FEC8), no part of a load; the wait for streaming: **invented**, for the port's frame order |
   | The 30 s add up over one screen | **Invented** |
   | A load or the scripts' fade gets the screen for 90 s at most, then it opens at once; before, the 90 s were for a load only | **Invented** |
   | The limits of 30 s and 90 s do not count while the pause menu or photo mode is up | **Invented** |
   | An update counts for 1 s at most (no HUD is built under a movie) | **Invented** |
   | Moves past the cover's 90 s no longer start it over | **Invented** |

6. **The log:** one line as each wipe back starts:
   `loading screen: wipe held 2.3 s for: world pieces 2.1 s, quiet updates in a
   row 0.2 s; up 17.2 s, loading under it: island tiles 12.0 s, world pieces
   14.9 s; ready (...)`. At a limit it ends `NOT READY, opened at the 30 s limit
   without: 2 world pieces`. The time held leaves out pauses. The cover's lines
   name what a limit went without.
7. **Verification:** `loading.rs`: `the_wipe_is_held_until_the_scene_is_ready`,
   `a_ready_scene_is_not_held`,
   `a_move_with_the_take_down_starts_the_count_again`,
   `the_wipe_opens_at_the_limit_and_names_what_was_not_ready`,
   `asking_again_does_not_start_the_limit_over`,
   `a_load_or_a_fade_that_never_ends_opens_the_wipe`,
   `a_pause_does_not_use_up_the_limits`; `cover.rs`:
   `streaming_waits_for_the_world_up_to_the_cap`,
   `the_cap_holds_against_endless_moves`,
   `the_cover_down_after_a_skipped_intro_names_what_was_not_ready`. No game files, window or movie.
   **Play check:** load a save, start a contract, fast travel. Watch each wipe
   and keep the `loading screen:`, `cover:` and `arrival:` lines.
8. **Risk:** something near her that never stops loading now costs up to 30 s
   of loading screen (the line says what). While the wipe is held the scripts
   go on, as they did through the wipe: she may have her controls back, and
   the scripts take their fade as over, before the picture opens. A fade the
   scripts mean to hold black for over 90 s, pauses left out, would open
   early. A load that asked and let go on alternate updates would use up
   neither limit; nothing found does. The cover's own 90 s still count under
   a pause, as before.
