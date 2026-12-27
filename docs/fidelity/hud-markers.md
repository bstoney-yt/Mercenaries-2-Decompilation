# HUD and UI: world markers, blips, waypoints, the minimap and the PDA

This page follows [hud.md](hud.md), which covers the `Gui*` events the
engine sends to the scripts. Here:

- where each piece of the HUD and UI lives (engine or scripts);
- the marker records behind objective blips, pickups, entrances and tags;
- what is built and drawn each frame, and how the camera changes it;
- the player's waypoint (the "target marker");
- the minimap's engine side;
- the GUI natives still missing, and a port checklist.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md): **Traced** (read in the code),
**Inferred** (reasoned from the code but not proven) and **Open**. Names in
`code font` are the names now given to these functions in the project's
Ghidra database (2026-12-02, tag `hud-2026-12-02`).

## Where each piece lives

| Piece | Side | Where in the 360 | Port |
|---|---|---|---|
| Objective blips, icons, discs, tripwires | engine | marker records (below) | `hud.rs` takes the arguments; `ui.rs` `world_markers` draws on-screen ones |
| Pickup and vehicle-entrance icons | engine | per-frame build steps 5 and 6 | `pickup_marker.rs`, `entrance_marker.rs` |
| Faction markers | engine | build step 4, binoculars only | no |
| Waypoint (target marker) | engine + GUI event | 0x824404E8, 0x82440018 | `screen_queries.rs` holds it; nothing sets it |
| Partner tags, revive count | engine (co-op) | build step 2 | parked (co-op) |
| Minimap widget, radius, animators | engine widget kind 3 + scripts | 0x823878F0, 0x82386B10 | `hud.rs` `Hud.Radar`, `radar_anim.rs` |
| PDA map | engine camera kind 3 + `MrxGuiPda` | 0x820EC928 | `pda_map.rs` |
| Shop and support menus | scripts (`MrxGui*`, Flash) | `GuiSupportMenuEnter` 0x8234F950 | see [progression.md](progression.md), [hud.md](hud.md) |
| HUD meters, reticle, ammo | scripts fed by `Gui*` events | see [hud.md](hud.md) | `hud.rs` |

**Traced:** the shop and support menus have no engine-side drawing. The
engine only sends `GuiSupportMenuEnter` and the scripts' Flash movies do
the rest; their ActionScript lives in the game's data.

## Marker records

**Traced.** Each marker is an object with its own guid (from the global
counter at 0x8313452C + 0x10) and a record in the marker store
(table 0x836567EC, store 0x83656804). Three makers:

| Maker | Kind | Model |
|---|---|---|
| `Marker_AddIcon` 0x823815D8 | icon (0) | none |
| `Marker_AddDisc` 0x823817E0 | disc (1) | 0xF84AEB3C |
| `Marker_AddTripwire` 0x82381970 | tripwire (2) | 0xC2DC97E1 |

The record:

| Offset | Field |
|---|---|
| +0x00 | flags: bits 2–3 kind (1 disc, 2 tripwire); 0x10 model made; 0x20 pulse; 0x40 made by `Pulse`; 0x80 has a yaw |
| +0x04 | width (tripwire) or radius (disc) |
| +0x08 | lift; −1 means "from the top of the followed object's body" ([gap note](gaps/bounty-markers.md)) |
| +0x0C | size on screen |
| +0x10 | yaw |
| +0x14, +0x18 | near and far fade distances |
| +0x1C | edge distance (−1: never pinned to the screen edge) |
| +0x20 | followed object's guid |
| +0x24 | model |
| +0x28 | icon |
| +0x2C | group name (for the group blip limit) |
| +0x30 | offset from the followed object |
| +0x3C | position |
| +0x48 | pulse colour |
| +0x60 | colour |

`Marker_Update` 0x82382578 runs each frame; `Marker_Remove` 0x82382280
removes one; `Marker_SetPosition` 0x82381BD8 and `Marker_SetFollow`
0x82381C58 move an existing one.

**Disc.** Once its model is loaded `Marker_Update` scales it by the radius and
puts its top node (0x08D14BA6) at 1 ÷ radius, so a disc is always 1 m high.
It fades out from 50 to 60 m ([gap note](gaps/objective-circle-opacity.md)).

**Pulse.** `Marker_Pulse` 0x82381EB0 on an object that has no marker makes
a blip for it: size 16, near 200, far 300, edge −1, flag 0x40.
`Marker_HaltPulse` 0x82382068 clears the pulse on up to 16 markers that
follow the object.

## Settings

**Traced.** The HUD's init (0x82374FB0) sets two views of each value:
[0] normal, [1] through the binoculars.

| Setting | Normal | Binoculars | Address |
|---|---|---|---|
| Pickup icon size | 12 | 12 | 0x82F14428 |
| Entrance icon size | 16 | 16 | 0x82F1442C |
| Faction marker size | 16 | 16 | 0x82F14430 |
| Pickup reach² | 400 (20 m) | 10000 (100 m) | 0x82F14438 |
| Entrance reach² | 100 (10 m) | 10000 (100 m) | 0x82F14440 |
| Faction reach² | 100 (10 m) | 10000 (100 m) | 0x82F14448 |
| Pickup icons on | yes | yes | 0x82F14450 |
| Entrance icons on | yes | yes | 0x82F14454 |
| Faction markers on | **no** | yes | 0x82F14458 |
| Blip limit per group | 5 (at most 10) | | 0x82F14434 |
| Tag fade | 25, 900 | | 0x82F14424, 0x82F14420 |
| Tag size, tags on | 20, on | | 0x82F0BEED, 0x82F0BEEF |

The natives `SetFactionMarkerVisibleDistance` (stores the square),
`EnableFactionMarkers`, `SetFactionMarkerSize` and `_MarkerSetBlipLimit`
(capped at 10) change them. **Traced from the scripts:** no script calls
the faction-marker natives, so faction markers show only in the
binoculars.

## Camera kinds

**Traced.** The active camera's kind (vtable +0x2C) picks the view:

- kind 4, the binoculars camera (class 0x820EC8D8, made at 0x824429F8):
  view [1], so 100 m icons and faction markers;
- kind 3, the PDA map camera (class 0x820EC928, made at 0x824419B8 and
  0x82442490): icon markers hidden, blips pinned to the screen edge.

## Each frame

**Traced.** `Hud_BuildMarkers` 0x823751B8 fills double-buffered lists
(the byte at +4 picks the buffer), in this order:

1. **Blips** (`Hud_BuildBlips` 0x82377B08). Per group (up to 32 groups),
   only the N nearest, N the blip limit; markers without a group are
   always drawn. Queued by 0x82377FD8 and 0x82378100, at most 192.
2. **Partner tags** (0x82377010, co-op): icon 0x500E0A1F when the partner is in view, 0x954CCBC6 when not, plus the
   distance and the revive countdown.
3. **Waypoint distance** (0x82377960): each player's target marker
   (player +0x444), distance in whole metres; tags queued by 0x82377390,
   at most 8.
4. **Faction markers** (0x82376858, each by 0x823766F0): from the
   `FactionMarker` store 0x83653A3C, skipping 0xF1FF0BB3, placed at the
   top of the model's bounds.
5. **Vehicle entrances** (0x82376A48; icon picked by 0x82376F08).
6. **Pickups** (0x82378890).

The icon list (0x823754B0) holds at most 256. 0x82376640 tests reach
against every player. The pulse timer (+0xCE70) gains dt × 2 and wraps
at 1.

## Drawing

**Traced.** The 2D pass 0x82396828 draws:

- **Icons** (0x82375590): only when the projected point is inside −1..1;
  a pickup draws its second icon; in the binoculars one record kind adds
  a number.
- **Blips** (0x82375DB0):
  - alpha 1 inside `near`, 0 beyond `far`, else
    (far² − d²) ÷ (far² − near²); flag 0x20000000 measures ground
    distance only;
  - within the edge distance, only the vertical is held: projected y is
    clamped to ±0.85 (an up or down arrow when it was clamped) and the
    pixel y kept within 0.075 h .. 0.925 h ± size. The x is never
    clamped outside the PDA map, and a blip is drawn only when its
    projected x and y are within −1..1 and its depth within 0..1, so a
    blip beside or behind the camera is not drawn at all;
  - on the PDA map camera both x and y are clamped to ±0.85 and both
    pixel coordinates kept within 7.5–92.5 %;
  - flag 0x80000000 draws a pulse ring of size × (1 + t) at alpha 1 − t;
  - flag 0x40000000 draws corner brackets (0x82378330) when the target
    has a `Label` tag 0xE6124E8D and a body.
- **Tags** (0x82377580): alpha from 0.25 at 5 m to 1 at 30 m; held
  within ±0.74 across and ±0.8 up.

## The waypoint (target marker)

**Traced.**

- **Setting it.** The binoculars camera's update (0x82442D00) calls
  `Waypoint_SetFromAim` 0x824404E8. That casts a ray along the view
  (0x82440908, through the world query 0x82167400) and takes the hit
  point. When the hit is an object of certain kinds, the waypoint
  follows that object; for one kind it is placed at that object's stored
  position raised by its height. If the player already has a waypoint
  that follows the same object, a message is shown instead.
- **The marker.** `Waypoint_Set` 0x82440018 makes (or moves) an icon
  marker with sizes 6 and 6, near 200, far 300, edge −1 (so never pinned
  to the edge), and keeps its guid at player +0x444. The texture is
  `MiniMap_Icon_Marker_B`, or `MiniMap_Icon_Marker_A` (colour 1, 0.5, 0)
  for the bound player in a networked session. It then sends the GUI
  event `SetTargetMarker` with the player number, x, y, z, the colour
  × 255, the texture and the followed guid. Only when the HUD is up
  (0x82DE698D).
- **Clearing it.** `Waypoint_Clear` 0x82440640 removes the marker, zeroes
  +0x444 and sends `SetTargetMarker` with only the player number.
  Called by the binoculars, the on-foot ride check and three others.
- **Co-op.** In a session of two or more, setting or clearing is sent to
  the partner (0x82437860, 0x824521C8). The receiver (0x824AE580) sets or
  clears it; while the world is loading it queues up to two
  (0x8365E268) and replays them later (0x824AE858). Parked with co-op.
- **Scripts.** `Player.GetAllTargetMarkerPos` reads it back (see
  `screen_queries.rs`); `MrxGuiPda` draws it on the PDA map.

**Inferred:** the two 6s are the marker's width and size on screen
(the record's first two floats); the 1 that follows is its lift.
**Open:** which button in the binoculars sets and clears it, and the
colour of `MiniMap_Icon_Marker_B` (single player).

## The minimap's engine side

**Traced.** The minimap is GUI widget kind 3.

- `Minimap_SetRadius` 0x823878F0: box ±r, level round(r × 0.1) + 15.
- Per-icon animators, found by icon hash (0x82388B58):
  `MinimapAnimateObjectiveSize` (native 0x82321168; object 0x38 bytes), `Minimap_Sonar`
  0x82386B10 (at most 8 rings; colour bytes ÷ 255) and
  `Minimap_Unanimate` 0x823870A8.

## GUI natives still missing

| Native | Sites | State |
|---|---|---|
| `Gui.FindGuiLocation` | 2 | Ported (`m2-game` `gui_location.rs`, 0x8231ABA8) |
| `Gui.OnShellLoaded` | 1 | Xbox sign-in and profile; **Inferred:** nothing needed on the PC |
| `_GuiInternal.MinimapAnimateObjectiveSize`, `...Sonar`, `MinimapUnanimateObjective` | 1 each | Served one level up by `Hud.Radar` in `hud.rs` |

The other `Gui*` natives have no call sites in the scripts or are empty
on the 360 too.

## Port checklist

1. **Edge pinning.** In `ui.rs` `world_markers`, within its edge
   distance clamp a blip's projected y to ±0.85 (up/down arrow when
   clamped), pixel y within 0.075 h .. 0.925 h ± size; never clamp x
   outside the PDA map, and skip blips whose x is outside −1..1 or that
   are behind the camera.
2. **Fade.** Already as the 360's (`mission.rs` `alpha_from`: 1 inside
   near, 0 beyond far, (far² − d²) ÷ (far² − near²) between, ground-only
   with `flat`). Nothing to do.
3. **Group limit.** Draw only the N nearest blips per group (N = 5 by
   default, at most 10, up to 32 groups); markers without a group always.
4. **Pulse ring and brackets.** Ring size × (1 + t), alpha 1 − t, t
   gaining 2 a second; brackets for `Label`-tagged targets.
5. **Binoculars view.** Rename "mode 4 unidentified" to the binoculars;
   use the [1] settings there: 100 m reach for pickups and entrances, and
   faction markers on.
6. **PDA map.** Hide icon markers and pin blips while the PDA map camera
   is active.
7. **Waypoint.** Set it from the binoculars' aim (ray hit; follow a hit
   object); one per player at +0x444; send `SetTargetMarker`; show the
   distance tag in whole metres; feed `GetAllTargetMarkerPos`.
8. **`Gui.FindGuiLocation`.** Port from the spec in lua-natives.md.

**Measure:** a unit test with a marker at near 200, far 300, edge 50:

- at 100 m in view: alpha 1, drawn at its projected place;
- at 250 m: alpha (90000 − 62500) ÷ (90000 − 40000) = 0.55;
- at 40 m in front, above the view: drawn at y +0.85 with an up arrow;
- at 40 m behind or to the side: not drawn (x and depth are never
  clamped outside the PDA map).

Today `world_markers` gets the first two right (its fade already matches)
and does not yet clamp y for the third.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x823815D8 | `Marker_AddIcon` | Make an icon marker |
| 0x823817E0 | `Marker_AddDisc` | Make a disc marker |
| 0x82381970 | `Marker_AddTripwire` | Make a tripwire marker |
| 0x82381BD8 | `Marker_SetPosition` | Move a marker |
| 0x82381C58 | `Marker_SetFollow` | Set the followed object |
| 0x82381EB0 | `Marker_Pulse` | Pulse, making a blip if needed |
| 0x82382068 | `Marker_HaltPulse` | Stop pulsing |
| 0x82382280 | `Marker_Remove` | Remove a marker |
| 0x82382578 | `Marker_Update` | Per-frame marker update |
| 0x82374FB0 | `Hud_InitMarkerSettings` | Set the two views of settings |
| 0x823751B8 | `Hud_BuildMarkers` | The per-frame build |
| 0x823754B0 | `Hud_QueueIcon` | Icon list, at most 256 |
| 0x82377B08 | `Hud_BuildBlips` | Blips with group limits |
| 0x82377010 | `Hud_BuildPartnerTags` | Co-op partner tags |
| 0x82377960 | `Hud_BuildWaypointTags` | Waypoint distance tags |
| 0x82376858 | `Hud_BuildFactionMarkers` | Faction markers |
| 0x82376A48 | `Hud_BuildEntranceIcons` | Vehicle entrances |
| 0x82378890 | `Hud_BuildPickupIcons` | Pickups |
| 0x82396828 | `Hud_Draw2D` | The 2D pass |
| 0x82375590 | `Hud_DrawIcons` | Icons |
| 0x82375DB0 | `Hud_DrawBlips` | Blips, fade, edge, ring |
| 0x82378330 | `Hud_DrawBrackets` | Corner brackets |
| 0x82377580 | `Hud_DrawTags` | Tags |
| 0x824404E8 | `Waypoint_SetFromAim` | Waypoint from the binoculars' aim |
| 0x82440908 | `Waypoint_AimRay` | The aim ray and its hit |
| 0x82440018 | `Waypoint_Set` | Make or move the waypoint, send the event |
| 0x82440640 | `Waypoint_Clear` | Remove it, send the event |
| 0x824AE580 | `Waypoint_NetReceive` | Co-op: the partner's set or clear |
| 0x824AE858 | `Waypoint_NetFlush` | Co-op: replay queued ones |
| 0x823878F0 | `Minimap_SetRadius` | Minimap box and level |
| 0x82386B10 | `Minimap_Sonar` | Sonar rings |
| 0x823870A8 | `Minimap_Unanimate` | Stop an icon's animators |

## Still open

- Which binoculars button sets and clears the waypoint.
- The single-player waypoint colour (`MiniMap_Icon_Marker_B`).
- What the scripts' Flash movies do with `SetTargetMarker`.
- The record kind that gets a number in the binoculars.
