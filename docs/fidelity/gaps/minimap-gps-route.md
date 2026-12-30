# Minimap: the GPS route of the PDA's beacon

Visual discrepancy, P2. Reported in #1639: a beacon set on the PDA's map
showed no route on the minimap. Fixed in code, needs a play check. The 360's
GPS step is in [front-end-gui-and-shell.md](../front-end-gui-and-shell.md),
its road search in [road-routes.md](../road-routes.md).

## The route's look

The playtest of 2026-12-29 found it wrong: a solid orange line, its colour
and width invented. Now read from the original.

**Original** (recovered code, `MinimapWidget_DrawTrail` 0x82388DC0, called
by the widget's draw 0x823879D0):

- The texture `global_radar_path` (0x51C1774D, set at 0x82388FE8), white
  dashes in a black rim, with no tint: all four colour values are 1.
- 8 wide (0x820CA19C), and 1/32 of the texture's length to each unit along
  (0x820F9398 = 0.03125). The texture is 32 long and holds two dashes, so a
  dash and its gap take 16. These units are the screen's pixels, not the
  HUD's units: the ends come from `Minimap_WorldToMap` 0x82389090, which has
  already scaled them by the view's height / 480 (0x8256D480,
  0x820F8BA8 = 1/480), and nothing scales the 8 and the 1/32 after it, as
  the icons' sizes are.
- The first piece starts at her, the next at its end, and the texture runs
  on from one to the next. A piece of 3 pixels or less is left out
  (0x820C7A20) and the next one starts where it would have.
- The first point outside the circle is drawn 2 units past the rim, in its
  direction from her, and nothing after it.
- The texture starts at 1 less the widget's +0xFF4. The widget's update
  0x82388420 adds the frame's time to that and takes off its whole part
  once it is over 1. So the dashes move **away from her**, once round the
  texture (two dashes, 32 pixels) for each 1 of that time. **Inferred:** the
  time is in seconds.
- The points behind her go (see below), so the line always starts at her.

**Ours, now** (`route_strokes` in `gamehud.rs`, `crates/m2-alpha/src/gps.rs`):
the same. **Inferred:** its layer (over the roads and zones, under the
icons, as the original's calls go); 720 lines on the 360's screen, by which
the port scales the pixels with the radar on any other screen.

**Not ported:** the shape factor (+0x2BD0) the original divides the width
by. It is 1 when the picture's shape is the screen's (0x8231A950).

## When a new route comes

The same playtest found that a new route takes about 15 s after leaving the
old one. **So it does in the original** (recovered code):

- The GPS step `PlayerSlot_PlaceStep` 0x82439930, run each frame, works the
  route out, hands it to the map, sets a wait of **15 s** (0x820B7B44) and
  starts again once that is below 0. Nothing in it looks at whether she has
  left the route.
- Its state (slot +0x388) is written in three places only: the step itself,
  a new destination (0x82438FD8, which starts it at once and empties the
  trail) and the clearing (0x82439190).
- Even then the new route is laid only if what is left of the old trail,
  from her on, is **at least as long as the new route's cost**
  (`RoadRoute_BuildPoints` 0x82260330, `GpsTrail_DistanceToEnd` 0x823889F8,
  by |dx| + |dz|). It may thus keep the old one for another 15 s.
- Opening the PDA lays the last searched route again by the same rule
  (0x82321D40 calls 0x82260278); it searches nothing.

What the player does see at once is the old route bending to her, as it is
drawn from her to its next point each frame. The port drew the old route's
points alone, so it lay still for up to 15 s. That is the change here; the
15 s stay.

**Ours, before:** the 15 s, but the trail replaced each time, however short
the old one's rest. **Ours, now** (`Gps::step`, `GpsRoute::lay`): as above.
The work is done on the HUD's own thread, so play's frames do not wait for
it.

## The points behind her, and arriving

**Original** (recovered code, 0x82388DC0, as it draws): the trail's first
point goes once the second is nearer her than it is to the first, and every
point up to the last one under 30 m from her goes (0x820F8C14 = 900,
squared). With the last one gone she has **arrived**: the minimap's next
update (0x82387F30) clears the destination by the function
`Player.ClearGPS` uses (0x82439190).

**Ours, before:** no point went, and the beacon stayed on arrival. **Ours,
now** (`Trail::pass`): the same, but each HUD frame, whether the minimap
shows or not. The PDA's map gets the same trail (0x82388870), so its line
is without the passed points too, from the next sending on.

**Not ported:** at each end of a route, the 360 takes the first junction of
the nearest road in place of the nearest junction when that road passes
nearer (0x822607B0, 0x8225F400). Where a route starts can differ by it.

## Verification

Synthetic tests: `the_minimaps_route_is_white_dashes_moving_away_from_her`,
`the_minimap_draws_the_route_to_a_waypoint`,
`a_new_route_comes_with_the_steps_next_go` (a clock of its own),
`a_new_route_is_laid_only_when_the_old_ones_rest_is_no_shorter`,
`the_points_she_has_passed_go`,
`the_route_shortens_as_she_goes_and_ends_on_arrival`,
`the_dashes_run_by_the_clock`,
`the_hud_draws_the_waypoint_and_forgets_it_when_the_scripts_clear_it`.
`--gps-route-check` (the look) and `--gps-check` (the PDA) play the game's
own HUD scripts; they need the game's data and were not run here. Nothing
was compared with a picture of the original.

## Not ported: GPS cleared on entering the game

The 360's `PlayerSlot_OnFlowState` 0x82439348 clears the destination when
the game flow enters `InGame` or three other states
([player-slot.md](../player-slot.md)). The port clears it only on the map's
command, `Player.ClearGPS` and arriving.

## A shadow over the minimap

Reported from the playtest of 2026-12-24 (native Linux). The layers the
original draws are now read from its code and data. The port drew the zones
over the roads; that this was the shadow is **inferred**: see [minimap-layers.md](minimap-layers.md).
