# The faction flag missing in a disguise (functional bug, P2)

Issue 1748, seen in play on 2026-12-24: disguised as VZ in a Puma Light Tank,
no flag stood above the vehicle's health, and the tip read "Disguised as ."
No game files or 360 program were at hand for this note: it was made from the
mapped notes, the port's code and the log lines quoted in the report. Changed
2026-12-25; not yet played.

1. **Original**:
   - The engine tells the vehicle box (`GuiVehicleNameUpdate`, on-fire
     0x82350678) the name, **the vehicle's own faction** or nil, and whether
     disguises work for the player, once, as the player sits down
     (recovered code, [hud.md](../hud.md)).
   - The HUD's scripts pick the flag's picture by that faction's guid
     (recovered data, as noted at `vehicle_name` in `gamehud.rs`; not read
     again).
   - That the flag stands in the tip's text: the text's `[flagvz]` tag
     (recovered data, from the log). Which picture the 360's text draw uses
     for it is **Unknown**.
2. **Ours, before**: two separate faults.
   - `Screen::expand` (`m2-game` `gui_runtime.rs`) filled a text's `%s` with
     the plain text of each argument. A flag, an icon or a pad button given as
     an argument has no text, so it was dropped.
   - The vehicle box's faction was guessed from the vehicle's label (a texture
     name, `vz_veh_...`; `vehicle_name`, `m2-alpha` `gamehud.rs`). The Puma's
     label gave none. The disguise asks the scripts (`vehicle_faction`,
     `mission.rs`), which did know.
3. **Difference**: no flag in either place.
4. **Likely cause**: as above. That the tag came as the text's argument
   (`[Tutorial.VehicleDisguise.Key1:[flagvz]]`) is **inferred** from the
   report's log and from the empty place before the full stop.
5. **Evidence available**: the log lines in the issue. The disguise filled to
   100, which the port's `Disguise::update` allows only with a faction from
   the scripts.
6. **Correction**:
   - An argument that holds a picture is put in as written, and the filled
     text's own reading makes the picture. Other arguments are unchanged.
   - The vehicle box is told the faction the scripts give the vehicle. The
     label's is used only where they give none (a civilian's or the PMC's
     vehicle, or before the scripts run).
   - It is told again if that faction changes. **Invented**: the port may
     learn it a frame after the player sits down.
7. **Verification**: `a_picture_given_as_an_argument_stays_a_picture`
   (`gui_runtime.rs`), `the_vehicle_box_is_told_the_faction_the_scripts_give`,
   `the_disguise_tips_flag_is_drawn` and
   `a_factions_guid_is_the_one_the_hud_keys_its_flag_by` (`gamehud.rs`).
   Two log lines tell the rest in play:
   - `hud flags: the vehicle box is told ... faction VZ (from the scripts)`
   - `hud flags: drawn: HUD_faction_VZ (picture of ...)`, on every change,
     with `its texture not read` if the archive did not give the picture.
8. **Risk**: colour words inside an argument that also holds a picture now
   colour the text after it.

## Not settled

- **Whether the flag above the health now shows.** The scripts own that
  widget. The tests show only that they are told the faction. If the first log
  line has the faction and the second no `picture of`, the fault is past the
  event.
- **`Player.GetVehicleDisguiseState`'s second answer** (0x82445778: the
  vehicle's root faction while disguised, else the player's own) is always nil
  in the port: nothing sets `ScriptWorld::disguise_seen_as`. Which scripts ask
  is not noted, so it is not shown to matter here and was left alone.
- **The third value.** hud.md calls it "whether disguises work for the
  player"; the port passes whether the player is disguised at that moment
  (disguises on and flag 0x40), so false on getting in, as in the log.
- hud.md's table "The port today" still lists the event as sent with two
  values; the port sends three.
