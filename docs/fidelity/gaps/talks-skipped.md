# Talks and briefings could not be skipped

Functional bug · fixed in code, **not yet play checked**. Playtest of
2026-12-29, item 3. `MrxBriefing` is the script module 0x51EE8F14, read from
its listing and told in our words; nothing was measured on Xenia.

| What | Original | Level |
|---|---|---|
| Which button | `selection`, pad code 6 (A); `cancel` (code 8) when `Sys.IsConfirmOnCircle` | Recovered data (`_CreateSkipEvent`); codes recovered code, 0x82357328 |
| When | 0.5 s after the scene starts; a press before that does nothing | Recovered data (`_CreateSkipEvent`) |
| Who | not a co-op client: `Net.IsClient` leaves at once, so one player alone or the host | Recovered data (`_CreateSkipEvent`) |
| Where | a contract's briefing scene, its accept and decline scenes, and every talk played as a voiced exchange (`_ProcessCheapCinematic`) | Recovered data (the three callers) |
| What it does | clears the subtitles, then calls the function that the scene also calls when it is heard out | Recovered data |
| The state after | the same function deletes the skip event, stops the lines, deletes the scene's timers and clip events, puts the people in their default pose and opens the next menu. A leftover event of the scene is ignored | Recovered data (`_CinematicComplete`, `_CleanupCinematic`, `_StopCheapCinematic`) |

**Ours, before:** Enter and a pad's A were told as `selection` to the HUD's
scripts only. The mission's scripts, which make the event, were told of the
left bumper alone, so their event never fired.

**Ours, now:** the press is told to both (`mission::selection`,
`crates/m2-alpha/src/mission/script_buttons.rs`). The wait, the end and the
clean-up are the game's own scripts; none is ours.

**Invented:** a press is not told with the pause menu or the PDA open or in
the free camera. Whether the 360 tells its scripts then is **Unknown**.
Enter as the key for A is the port's own, as in its menus. With a dialog box
up the press is the box's, as before.

**Listeners.** Of the script listings we have, only `MrxBriefing` and the
fanfares wait for `selection`. The fanfares run in the HUD's scripts, which
were told already.

## Not established

- Joining players in the port's co-op: `Net.IsClient` was not looked at there.
- The script was not run in a test: the port cannot open the 360 archive, and
  no PC install was at hand. The test plays a made-up talk of the same shape.

## Checks

- `a_talk_is_skipped_and_ends_as_one_heard_out` (`script_buttons.rs`).
- Play check: start an HQ briefing, wait a second and press Enter; once more
  with the pad's A. The confirm window must come up once, and the contract
  start when it is accepted. Do the same in the accept scene and in a job's
  talk. Press at once too: nothing for the first half second. Log line:
  `mission: selection pressed in a scene, told to the scripts (a skip)`.
