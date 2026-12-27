# Minimap: the GPS route of the PDA's beacon

Visual discrepancy, P2. Reported in #1639: a beacon set on the PDA's map
showed no route on the minimap. Fixed in code, needs a play check. The 360's
GPS step is in [front-end-gui-and-shell.md](../front-end-gui-and-shell.md),
its road search in [road-routes.md](../road-routes.md).

## The route's look is invented

- **Original:** the 360 draws the route on the minimap
  (`MinimapWidget_DrawTrail` 0x82388DC0, recovered code). **Unknown:** its
  colour and its width. **Inferred:** it lies over the radar's movie and
  under the icons, the order of the calls
  ([minimap-layers.md](minimap-layers.md)).
- **Ours, before:** nothing drew it there.
- **Ours, now** (`crates/m2-alpha/src/gps.rs`; `TRAIL` and `minimap` in
  `gamehud.rs`): drawn along its roads, turned with the map and cut at the
  rim. **Invented:** its colour (RGBA 255, 160, 0, 255) and its width (a paved
  road's). **Inferred:** its layer (over the roads and zones, under the
  objective markers, as the original's calls go), and that the route is worked
  out with the PDA shut.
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

## A shadow over the minimap

Reported from the playtest of 2026-12-24 (native Linux). The layers the
original draws are now read from its code and data. The port drew the zones
over the roads; that this was the shadow is **inferred**: see [minimap-layers.md](minimap-layers.md).
