# The minimap's layers: a zone darkened the roads

Visual discrepancy, P2. Playtest of 2026-12-24, native Linux: "a shadow over
the minimap", the disc nearly black, the roads dull yellow. The port
drew zones over the roads, the original under them: fixed in code. That this
is what Brendan saw is **inferred** and needs a play check. This answers the open section of
[minimap-gps-route.md](minimap-gps-route.md).

## What the original draws

**Recovered code** (Xbox 360). The widgets' draw 0x82380E50 (called by
`Gui_Draw2D` 0x8236E790) goes through the widgets once and leaves the Flash
movies out; then come, in this order:

1. The minimap's backdrop (0x82387E78): one quad of the border texture, its
   place, size and turn set in 0x82388BC0 (the texture's own size of 154,
   turned with the map). Its colour is white at full alpha, so the texture
   shows as it is.
2. The Flash movies, `minimap.gfx` among them.
3. The minimap widget itself (0x823879D0): the GPS trail, the icons from sort
   7 to 1, the players' squares.

That the screen shows them in the order of these calls is **inferred**: the
quads and the movies step one shared draw key (0x831226B0).

The first pass draws step 3 once already, under the backdrop. An icon that
is not see-through hides that copy; the port does not draw it.

**Recovered data** (the 360's `vz.wad`):

- `global_gui_hud_radar` is 256 x 256, black at alpha 162 all over the disc.
  The land therefore shows 36% of the scene. The render targets created in
  0x82565FE0 are plain 8-bit formats, not gamma ones, so nothing found there
  makes the HUD blend in linear light.
- In `minimap.gfx` the map holds `zoneHolder_mc` at depth 1, `roads_mc` at
  depth 3 and `tether_mc` at depth 10. `roads_mc` is one shape of the sea
  (RGB 64, 128, 255 at alpha 77) and the roads (RGB 96, 96, 32, opaque). So a
  zone lies **under** the sea and the roads.
- The tether, a half see-through red, starts hidden and is only shown with
  two players (0x823891E0).
- The scripts add two kinds of zone, both at alpha 160 of 255: the world's
  boundary, black outside its outline, and a faction's zone, RGB 64, 0, 0
  inside its outline.

No other dark layer was found, over or under the disc.

## What the port did

| Layer | Original | Port before | Port now |
|---|---|---|---|
| Backdrop | black at 162, white tint | same | same |
| Zones | under the sea and roads | over both | under the roads, over the sea |
| Sea | 64, 128, 255 at 77 | 41, 57, 88, opaque (fitted) | unchanged |
| Roads | 96, 96, 32, opaque | 134, 124, 37 (fitted) | unchanged |
| Trail, icons, player | over the movie (inferred) | same | same |

The original column gives what its data and calls say, not a measured
screen. Zones stay over the port's sea on purpose: the original's sea lets
them through, the port's opaque one would hide them.

With a zone on top the port's road colour came out at (50, 46, 14) in the
boundary's black and (90, 46, 14) in a faction's red; it is now (134, 124, 37)
in both. The land in a zone is as dark as before, which is the original's
order: 14% of the scene, plus the zone's colour.

## Linux and Windows

The same quads go to every graphics backend. One thing can differ: the HUD
blends in gamma only where the window's surface can be viewed without sRGB.
In wgpu 30 Direct3D 12 always can, Vulkan only with the driver's
`VK_KHR_swapchain_mutable_format`, OpenGL not. Without it the land shows about
64% rather than 36%, so this makes the disc **lighter** and does not explain
the report. The log line `ui: the HUD is drawn in` says which it is: a name
ending in `Srgb` is the lighter case.

## Not settled

- **The roads' colour.** The movie's strokes are darker than every
  measurement of footage (PC 134, 124, 37; Xbox 360 194, 166, 75). What
  lightens them is **unknown**, so the fitted colour stays.
- **The sea's colour.** The movie's fill is see-through, yet the footage of
  the PC version was measured as (41, 57, 88) "over different scenes alike",
  so opaque or nearly. The two do not fit. Over the backdrop the fill would
  come to (24, 43, 82) on a grey scene of 20, (39, 59, 97) on 80 and
  (70, 89, 128) on 200. The footage was not at hand to measure again, and
  the movie's road colour does not match the screen either, so the fitted
  sea stays. **To settle it:** two frames of the original by the coast, over
  a dark and a bright scene, with the sea and the land of the disc in both.
- A few of the movie's strokes (2% of the stroked area) are black at alpha
  191; the port draws them as roads.
- The state the 360 sets for these quads' blending was not read; ordinary
  alpha blending is **inferred** from the texture and the PC footage.
- Which zone she was in on 2026-12-24 is not known. No recorded frame of the
  original inside a zone was compared.

## Verification

`a_zone_lies_over_the_backdrop_and_the_sea_and_under_the_roads`
(`gamehud.rs`), which fails on the code before.

Play check, by day, looking at the minimap:

1. Walk into a hostile faction's zone. The land turns dark with a red tint;
   the roads keep the olive they have outside it.
2. In the first contract, go near the edge of the world's boundary. The land
   past the edge is black-shaded; the roads there keep their olive.
3. By the coast, outside any zone, the sea is the same flat dark blue as
   before, whatever is behind it. If the original is at hand, compare it over
   a dark and a bright scene (see above).

If the disc is still nearly black with `radar zones: 0` in the log, a zone is
not the cause.

Log lines to keep: `radar zones:` (each zone's fill, and which side of its
outline), `minimap: the disc's layers:`, `minimap: the backdrop`,
`ui: the HUD is drawn in`.
