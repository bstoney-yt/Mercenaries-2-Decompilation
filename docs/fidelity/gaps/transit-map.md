# Transit map: a player could not see or answer where to fly

Functional bug · P1 · fixed in code, needs a play check. From the play test of
2026-12-24 (OilCon002, "Enter the Lucky Lady"). No earlier note maps the
transit map: [hud.md](../hud.md) says the PDA goes through the HUD's scripts,
[hud-markers.md](../hud-markers.md) maps the PDA map's camera and icons, and
neither covers its landing zones.

1. **Original:** Recovered from the scripts by an earlier port of the callback
   (`mission.rs`, `DIALOG_BOXES`): `MrxTransit.OpenInterface` asks the PDA
   widget to `OpenTransitInterface(zones, callback, data)`, one map at a time
   (`bActive`), and the answer runs as `callback(zone, picked, unpack(data))`.
   [progression.md](../progression.md) and [hud.md](../hud.md): one script
   state holds the HUD and the mission. **Unknown:** how the map shows the
   zones, which buttons pick, what the scripts do with a cancel, and any
   360 address for it.
2. **Ours, before:** the HUD runs in a Lua state of its own. Once the mission's
   state had a PDA too (`MrxGuiManager.CreateGui`), `GetWidgetByNameAndOwner`
   answered that one, and the map opened there: not drawn, and handed no pad
   or key. The stand-in `Transit` box was never reached. From the play log: at
   2435 s the scripts ask for game state `PDA` and hide the HUD, the open sound
   plays, and no `dialog box up` line follows; the state goes to `ingame` and
   the HUD comes back only at the villa's door, 289 s later.
3. **Difference:** no map, no HUD, and nothing to answer. The box itself had no
   drawing either, and only autoplay answered it.
4. **Correction:**
   - The mission's own PDA hands `OpenTransitInterface` to the port. The zones
     come up as a list in the game's own dialog box, the one the HQ menus use,
     so its pad and keyboard handling apply. **Invented:** a list for a map,
     its title and "More...", seven zones at a time, the zones' order from
     `nSortOrder` (a field of the zones; that it orders a list is inferred),
     and `Exit` as the last option.
   - B, Back, Backspace or Escape leaves it, with `callback(0, false)`. Back is
     the PDA's own button on the 360; that it shuts this map there is inferred,
     and it leaves no other box here. Inferred from
     the log: the box's sixth value after its arguments is the option B picks
     (3 of 3 in the villa's menu, where B answered 3).
   - Once it is answered, a game state still `PDA` goes to `ingame`, which the
     log shows as the PDA shuts. If no HUD can show the box, it is left
     (invented).
   - Autoplay picks one of the same options.
   - The helicopter she last got out of can be boarded again without its
     marker (invented, as is the port's "Get in"): the scripts take the marker
     off as she boards and put it back only when she is 20 m away.
5. **Not done:** the PDA's own map with its zones. It needs the game's data to
   check that its movie draws them and answers a pick.
6. **Verification:** synthetic tests only, without autoplay:
   `a_player_picks_where_to_fly_with_the_pad_and_the_keyboard`,
   `a_player_leaves_the_transit_map_with_b_back_escape_or_its_exit_and_can_ask_again`,
   `back_leaves_the_transit_map_and_no_other_box`,
   `many_landing_zones_are_shown_a_box_at_a_time`,
   `a_transit_map_nothing_can_show_is_left`,
   `she_can_board_the_helicopter_she_got_out_of_again`.
7. **For the play check:** finish OilCon002 by flying home; and once leave the
   list with B, get out, get in again and pick. Look at whether the list comes
   up a second time after landing (autoplay met that; B leaves it), and that
   the zones read as names.

## Other boxes the scripts wait on

Read in the code: `Display`, `Scroll` and `Numeric` boxes, the shop and the
fanfares are all drawn and answered by the HUD's scripts. The transit map was
the only one that autoplay alone answered. Autoplay also closes timed
fanfares itself, but only when it runs with no HUD; in play the HUD does.
Calls the mission's scripts make on other widgets of their own state, unseen
in the same way, would not show in this list: the scripts are game data and
were not read here.
