# The Flash UI renderer, kill volumes and event queue readers

This page covers the uncited functions of 0x82200000-0x82207FFF of the
Xbox 360 program, plus one shell loader at 0x8220D5F8 (the zlib code at
0x8220BB80-0x8220D000 is described in [debris.md](debris.md)):

- the **renderer behind the Flash menus and HUD**: blend modes, colour
  transforms, masks, glyph batches and its vertex buffer cache;
- the textures it draws with: mip dropping, placeholder and solid
  colour textures;
- a **kill volume** that kills everything inside it, riders included;
- how **event queues with several readers** work: each reader takes a
  bit, reads its own events, and an event is dropped once every reader
  has read it.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `uirender-2026-12-02`). The HUD and menus themselves
are in [hud.md](hud.md) and [hud-markers.md](hud-markers.md); this page is the drawing layer under them.

## Summary

- Inferred (from the shape of the code): the `UiDraw_*` functions are
  the draw layer of the Flash player used for menus and the HUD. Colours
  arrive as bytes and are scaled by 1/255; a colour transform is a
  multiply and an add per channel (`UiDraw_SetColourTransform`
  0x822001B8). There are **15 blend modes** (0 to 14; anything higher
  falls back to 0), looked up in table 0x82DE89D8, three render states
  each (`UiDraw_SetBlendMode` 0x82200948). A stack keeps them
  (`UiDraw_PushBlendMode` 0x82200A10, `UiDraw_PopBlendMode` 0x82200A88);
  only modes above 2 change the state.
- Traced: in blend modes 3 and 6 the colour is premultiplied toward
  white by its alpha (`UiDraw_SetColour` 0x82200C40):
  `c' = (c - 1) a + 1`.
- Traced: **masks are drawn with the stencil buffer**
  (`UiDraw_BeginMask` 0x82201738, `UiDraw_EndMask` 0x82201A88,
  `UiDraw_DisableMask` 0x82201BF8): the first mask sets the stencil,
  nested masks raise or lower the reference by one.
- Traced: the frame's projection maps the movie's rectangle to the
  screen (`UiDraw_BeginFrame` 0x82200348), with a separate path for
  split view (state 3) that halves the width.
- Traced: vertex and index buffers are cached (`UiCache_GetBuffer`
  0x82202328). A new vertex buffer is refused once **2 MB** are held
  (0x83133EB4). Each frame, entries unused for more than 5 frames are
  candidates, and the oldest is freed once more than **20,000** units
  are held (`UiDraw_EvictCache` 0x822020D0).
- Traced: textures drop mip levels when asked
  (`UiTexture_DropMips` 0x822034D8). Missing textures are drawn with a
  placeholder pattern written straight into compressed blocks
  (`UiTexture_FillPlaceholder` 0x82203D80, format 0x1A200152).
  `SolidTexture_Get` 0x822047F0 keeps six cached 4x4 solid textures:
  black or mid grey (0.5, 0.5, 1.0) for three formats. They stand in for
  specular and normal maps at the coarsest level
  ([gaps/road-sign-faces.md](gaps/road-sign-faces.md)).
- Traced: **kill volume** (`KillVolume_Apply` 0x82205468): for every
  object in store 0x836513E8 flagged 1 (and then 2), if its place is
  inside the volume, the object and anyone riding it are killed
  (`KillVolume_TestObject` 0x822053B0, `Object_KillWithRiders`).
- Traced: **event queues with readers**. The death queue 0x831B21C0
  allows **32 readers**; queues 0x8322DA60 and 0x83232DB0 (model state
  machines) allow **8**. Each event is 12 bytes and carries a bit per
  reader that has not read it yet. A reader takes the next free bit
  (`DeathQueue_AddReader` 0x82206498 and the others), reads only its own
  unread events (`Queue8322DA60_Read` 0x822065B8,
  `ModelSmQueue_Read` 0x82206950), and the queue is compacted once an
  event's last bit is cleared (`DeathQueue_Compact` 0x82206C68 and the
  others). Removing a reader clears its bit from every event.
- The port: its HUD and menus are drawn by its own renderer through
  `RenderBackend`; it has no Flash player. Its event queues are Rust
  channels with no reader limit.

## Smaller pieces (recovered code)

- `ContextAction_Subscribe` 0x82206F90 joins the death queue under the
  name `PgSysContextAction` (the context action prompt system);
  `ModelEvents_Subscribe` 0x822051C8 joins three queues at once.
- `Hier_IsRelated` 0x82205098 says whether one node is an ancestor of
  the other in a parent table.
- `ResRing_Drain` 0x82204D58 drains a lock-free ring of resource
  requests, then drops level resources nothing uses
  (`ResMgr_DropUnusedLevel` 0x82204CB0).
- `ShellRes_LoadOrRelease` 0x8220D5F8 loads or releases the list of
  shell resources at 0x82B7CD18 (and a second list at 0x82B7CD40 when
  leaving).
- `Lua_PushStringN` 0x82206EB8 pushes a string (whole, or of a given
  length) onto a Lua stack.
- `UiSlots_Add` 0x822028D8 fills the first of 10 free slots and gives it
  an id counting to 10,000 (Open: what the slots are).

## The port today

| What | 360 | Rust |
|---|---|---|
| Menu and HUD drawing | Flash player, 15 blend modes, stencil masks | own renderer; multiply (mode 3) draws `under x ((c - 1) a + 1)`, the 360's rule (`m2-alpha` `multiply.rs`); no movie uses another mode but normal (census, GAPS U1) |
| Missing UI texture | a placeholder pattern with text written into DXT1 blocks (0x82203D80, colours from a table of eight) | left undrawn (not ported: a development aid) |
| UI buffer cache | 2 MB of vertex buffers, eviction after 5 frames | not modelled |
| Kill volume | kills the object and its riders | check |
| Event queue readers | 32 (deaths) or 8 per queue, one bit each | Rust channels |

## Port checklist

1. Where the port's HUD blends, use the 360 rule for modes 3 and 6:
   colour moves toward white by alpha, `c' = (c - 1) a + 1`.
2. Kill volumes kill the vehicle and everyone riding it.
3. Missing UI textures should show a visible placeholder, not nothing.

## Measurement

Coverage: 74 functions newly cited (72 named, tag `uirender-2026-12-02`,
and `ResHandle_AddLevelRef`/`ResHandle_DropLevelRef`, named earlier):
7,405 to 7,479 of 38,832 functions (19.07% to 19.26%).

For the port: put a loaded vehicle in a kill volume and count the
riders left alive (360: none).

## Still open

- The 15 blend modes' names and states (table 0x82DE89D8).
- What `UiSlots_Add`'s 10 slots are.
- What queue 0x8322DA60 carries.
