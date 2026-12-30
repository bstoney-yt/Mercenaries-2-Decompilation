# Saving from the pause menu: the notice hung, the list was stale, the time was UTC (P2)

Reported from play on 2026-12-29 (build 81ad223c): "Saving" stayed up for
over 30 seconds, the slot just saved still looked empty, picking the first
slot did nothing, and the slot's time was 5 hours ahead. Compared 2026-12-30
with the 360's code and its `pause_menu` movie; not yet played.

1. **Original**:

   | What it does | Evidence |
   |---|---|
   | The save's steps run in the Pause state too, not only in play, and going idle after the save ends the notice | Recovered code: `GameStatePause_Update` 0x8220E440 calls `SaveMgr_Step` 0x8239D398; `SaveMgr_Request` 0x8239BBD8 |
   | The notice of a save the player makes is a box; the icon (`ShowSaveIcon`, `HideSaveIcon`) is for the autosave | Recovered code: 0x8239BBD8, by the flag at +0x5380 |
   | A save done in the Pause state empties the movie's list and tells it every save again, if a flag is set (+0x63 of the object at 0x83134130) and a box is still up. With the flag clear it only calls the movie's `saveCompleteContinue` (0x8237B940) | Recovered code: `SaveMgr_OnStepDone` 0x8239BE98 (step 0x10), `SaveMgr_AfterLoad` 0x8239BA58 (state 0xC8192FE5 is `Pause`), 0x8237E2F0 |
   | That flag is set as the game goes from the front end into play (0x82211C48; also 0x82215FD8 at boot, on a start-up switch) and cleared as play is unloaded (0x82210480) | Recovered code: those three writes, the only ones found. That it is therefore set whenever play is paused is **Inferred** |
   | That the player's own save takes this way | **Inferred**: its box goes down only after the call (`Shell_IsBusy` 0x8237B9A8 counts a box). With nothing up, the same function goes back to play instead |
   | Told its saves again, the movie redraws the list if the save or load screen is up | Recovered data: the `pause_menu` movie, `refreshSaveLoadgames` |
   | Picking the autosave's slot plays the error sound and asks for a box of its own (`messageCantOverwriteAutosave`) in place of the overwrite question | Recovered data: the movie, `saveGameMessage` |
   | The engine puts that box up: a notice with one button and no cancel | Recovered code: the box table 0x8237D310, key 0xAE492F15 (the command's hash); 0x8237B618 |
   | The engine hears each command of the movie before the scripts, closes this box on its button and leaves the scripts out of it | Recovered code: 0x82373710, 0x8237BA08 (box code 0x33) |
   | The scripts have a `messageButton` handler of their own, for the Medevac box. It does nothing when that box is not asked about | Recovered data: vz_344e1959 597, 703-715 |
   | The movie does not close a one-button box itself, but on its test path | Recovered data: the movie's popup key listener (`messageButton`) |
   | A save is stamped in UTC and listed in local time: the console's time zone, with daylight time if it was in force at the moment of the save | Recovered code: 0x8285FA40; `Save_FormatTime` 0x8239E8D0, 0x8285F9E0, 0x8285F670, the zone 0x8286BEE0 |

2. **Ours, before**: the icon's 2 s were counted only by `Game::step`, which
   stands still in the pause menu. The menu's list was read as the menu
   opened and never again. `messageCantOverwriteAutosave` had no answer. The
   time was written as stamped, in UTC.
3. **Difference**: as reported.
4. **Correction**: the time counts on while the world waits
   (`waiting_tick`, `main.rs`), in photo mode too. After a save the list is
   read again and the movie told it (`Native::calls`, `pause.rs`). The
   autosave's box is answered, and closed on its button, which is taken before
   the scripts hear it (`hear_commands`, `gamehud.rs`). The time is local
   (`local_time.rs`, by the operating system's own calls).
5. **Verification**: `the_saving_notice_ends_while_the_world_waits`,
   `a_save_from_the_menu_fills_its_slot_at_once` (`main.rs`);
   `the_autosaves_notice_closes_though_the_scripts_hear_its_button`
   (`gamehud.rs`, through the routing and a script handler);
   `a_new_save_is_listed_at_once`, `save_times_are_on_the_players_clock`,
   `the_autosaves_slot_says_it_cant_be_saved_over` (`pause.rs`);
   `windows_answers_by_the_zones_rules_at_the_moment_asked_about` and its
   Unix twin (`local_time.rs`).

## Not settled

- **The 2 s, and the icon for the player's own save**, stay as they were:
  the second between fading in and out is Invented, and the 360 has a box
  there.
- **The time's form** stays `HH:MM:SS | MM/DD/YYYY`. The 360's is
  `MM/DD/YY HH:MM:SS`, by region ([save-slots.md](../save-slots.md)).
- **The PC's movie** was not read here, only the 360's. That it asks for the
  autosave's box under the same name, and leaves closing it to the engine,
  is Inferred from the commands the two are known to share.
- **The other boxes' buttons** (Quit, Save, Load) still go to the scripts
  first here, where the 360's engine takes them. Unchanged, and not looked
  into: whether a No leaves its box up was not reported from play.
- **Which slot is the autosave's** stays a fixed one, the list's first; the
  360's is any of its 50.
