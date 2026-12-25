# Minimap: the GPS route of the PDA's beacon

Visual discrepancy, P2. Reported in #1639: a beacon set on the PDA's map
showed no route on the minimap. Fixed in code, needs a play check. The 360's
GPS step is in [front-end-gui-and-shell.md](../front-end-gui-and-shell.md),
its road search in [road-routes.md](../road-routes.md).

## The route's look is invented

- **Original:** the 360 draws the route on the minimap
  (`MinimapWidget_DrawTrail` 0x82388DC0, recovered code). **Unknown:** its
  colour, its width and which layers it lies between.
- **Ours, before:** nothing drew it there.
- **Ours, now** (`crates/m2-alpha/src/gps.rs`; `TRAIL` and `minimap` in
  `gamehud.rs`): drawn along its roads, turned with the map and cut at the
  rim. **Invented:** its colour (RGBA 255, 160, 0, 255), its width (a paved
  road's) and its layer (over the roads and zones, under the objective
  markers). **Inferred:** the route is worked out with the PDA shut.
- **Verification:** synthetic tests only:
  `the_minimap_draws_the_route_to_a_waypoint`,
  `the_hud_draws_the_waypoint_and_forgets_it_when_the_scripts_clear_it`,
  `the_scripts_clearing_the_gps_is_counted_for_the_hud` and those in
  `gps.rs`. `--gps-check` has a PASS or FAIL line for each part; it needs the
  game's data and was not run.
- **To settle the look:** trace what 0x82388DC0 passes to its drawing calls,
  or compare with footage of the original.

## Not ported: GPS cleared on entering the game

The 360's `PlayerSlot_OnFlowState` 0x82439348 clears the destination when
the game flow enters `InGame` or three other states
([player-slot.md](../player-slot.md)). The port clears it only on the map's
command and `Player.ClearGPS`.

## Unexplained: a shadow over the minimap

Unknown pending investigation. Playtest of 2026-12-24, native Linux: the disc
looked nearly black, the roads dull yellow. **Not fixed**; no brightness was
changed.

- **Ours:** one backdrop (`global_gui_hud_radar`, black at alpha 162 by the
  module doc's reading of a copy), so the land shows 36% of the scene, as
  fitted to PC footage (**Approximated**).
- **Unknown:** whether something else is drawn over or under it, or whether
  it is that 36% over a dark scene.
- **What the log now says:** `minimap: the disc's layers:` (the minimaps
  drawn, and all else over the middle of one), `minimap: the backdrop` (its
  texture's size and its disc's RGBA) and `ui: the HUD is drawn in` (the
  format the HUD blends in). Send these lines with the next play test, with
  the disc's look by day beside the original's.
