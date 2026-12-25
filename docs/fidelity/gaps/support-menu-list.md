# Support menu: no list, refused calls unsaid, the smoke unseen

Reported from play on 2026-12-24 in OilCon002: the support menu opened with
nothing in it, so support could only be picked blind. The mapped notes are
[support-strikes.md](../support-strikes.md),
[factions.md](../factions.md#support-and-strikes),
[economy.md](../economy.md) (what a call costs) and
[hud.md](../hud.md); this page says where the port differs from them.

## No list drawn (functional bug)

- **Original:** the menu is the scripts' own widget (`"Support Menu"`). On
  the 360 one script state holds it and the support manager, so what a
  contract gives or takes back is on it at once. The engine only posts
  `SupportMenu` `Enter` and draws nothing itself (recovered code,
  0x8234F998, [hud-markers.md](../hud-markers.md)).
- **Ours, before:** the HUD runs in a Lua state of its own, and
  `feed_support` (`crates/m2-alpha/src/gamehud.rs`) passed it the Satellite
  Guided Bomb only, and only while that was the line chosen. In OilCon002
  she held up to four other items (`OC_ClusterBomb`, `OilCon002_Delivery`,
  `OilCon002_EXT`, `OilCon002_OC`), none of which reached the HUD. This
  follows from the code; it was not re-run with the game's data.
- **Also found:** the line chosen was kept by number. An item given or taken
  back (the delivery, on entering and leaving a circle) moved the choice to
  another item.
- **Correction (Invented):** the port draws a list of its own at the left of
  the screen (`ui.rs` `support_list`): every item with its name, count, cost
  and designator, the chosen one on a bar. The names, counts and costs are
  the scripts' (`MrxSupportData`, `MrxPmc`). An item the scripts keep no
  count for shows none. The Satellite Guided Bomb alone still uses the
  game's own box, as checked against the footage.
- **Costs:** `nCashCost` and `nFuelCost` as the catalogue has them; a free
  item says `FREE`. An item from her stockpile takes only fuel when called
  (economy.md), so its cash figure is what it is sold for.
  `FREE` is of cash only: a free use still takes the item's fuel, and is used
  up before any other (economy.md, From samples), so its fuel is shown too.
- **Unknown:** how the scripts' menu orders and steers several items. To
  settle it, read the listing of the menu's module on a machine with the
  game (`cargo run -p m2-game --example support -- <vz.wad> --listing
  <module>`). Then every item can go to that menu and this list can go.

## Refused calls say nothing (functional bug)

- **What the log shows:** all 11 refusals fall while the helicopter pilot is
  out. `Commence` answered false, and the only word was the scripts' own
  `print` of "Copter unavailable!" as he left.
- **Original:** the scripts' menu greys an item whose recruit
  `MrxSupportManager.IsRecruitAvailable` does not find free (from the
  scripts, as noted in `m2-game` `gui_runtime.rs`). No engine code for this
  is known. Whether picking a grey item also shows or plays something is
  **Unknown**.
- **Ours, now:** such an item is grey in the list and says "Copter
  unavailable" (the recruit's name is the scripts'). **Inferred:** a state
  of `true` in `_tRecruitStates` is free (the shop check frees recruits by
  setting it). For any other state `IsRecruitAvailable` is asked, and an item
  it finds free is not greyed. The item can still be picked; the scripts
  decide.
- **Invented:** a refused call puts a red line in the HUD's message box, in
  the wording of the scripts' other denials
  (`[red][PDA.Support.denied.denied]`), with the item and who is out.
- **A mark turned down where it lies** (`MrxSupport.DenialMessage`): in the
  same log it reached the port as a `print` only; the HUD got no message box
  call for it. The port now shows the red "denied" line, unless the
  scripts made a HUD call for it.
- **Invented:** that line gives no reason. The scripts pass a key for it
  (`basic` in this log; `medium`, `jammer`, `nodrop`), which is no text for
  the player, so it goes to the console only. **Unknown:** how, or whether,
  the scripts turn the key into words. To settle it, read `DenialMessage` in
  the listing of `MrxSupport` and look its strings up in the string table.

## The smoke has no count and is not in the hand (behavioral discrepancy)

- **Original:** a designator is a temporary secondary weapon in the place of
  hers (`Weapon_AttachInHand` 0x82291020, list flag 0x40), the explosives
  box counts the secondary in use (`EvGuiAmmo_Test` 0x8234D030), and a
  thrown weapon is spawned in the hand (`Thrown_SpawnInHand` 0x8227F1C8)
  (recovered code). That the box therefore shows the smoke is **Inferred**.
- **Ours, before:** `item_to_hold` gave nothing for a designator, so the log
  read "lets go of nothing held" and its throw check failed each time; the
  box went on counting grenades.
- **Ours, now:** its ammunition's model is in the hand its template names,
  from the grab to the release, and the box shows its icon (`WeaponUI`) and
  count until it goes.
- **Still different:** the thrown smoke is not drawn in flight; and after a
  denial the scripts give the smoke back (`SetReserveAmmo` 1), which the
  port does not make throwable again, so she must call once more.

## Verification

Synthetic data only: `the_open_menu_lists_every_item_as_they_are_given_and_taken_back`,
`the_satellite_bomb_alone_is_left_to_the_games_own_box`,
`the_support_menus_list_is_drawn_around_the_chosen_line`,
`a_refused_call_names_the_item_and_who_is_out`,
`a_refused_call_is_told_once_each`,
`a_denied_marks_reason_key_is_not_shown_to_her`, `the_scripts_support_denials_are_counted`,
`a_recruit_out_on_a_call_is_named_for_the_items_that_need_them` and
`a_throw_without_a_grab_puts_the_grenade_in_her_hand_as_it_begins`.

**Play check needed:** in OilCon002, inside a listening post's circle, open
the menu and go through every item with the pad and with the keys; call the
listening post and see the smoke in her hand and its count; call again while
the helicopter is out and see the grey line and the red message.
