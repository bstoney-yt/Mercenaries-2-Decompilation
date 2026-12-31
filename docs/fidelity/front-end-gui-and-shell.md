# The front end: Flash movies, the shell, the minimap and HUD text

This page covers the uncited functions of 0x82360000-0x8239FFFF of the
Xbox 360 program. Most of them are the **front end**: the layer that runs
the Flash movies used for menus and the HUD, the shell's save and profile
flow, the minimap movie and the HUD's own text and icon drawing. The rest
are a few gameplay helpers found in the same block (the alarm message,
homing targets, a trajectory test, a debris direction).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `frontend-2026-12-02`). The drawing layer under the
movies is in [ui-renderer-and-event-readers.md](ui-renderer-and-event-readers.md);
the HUD in [hud.md](hud.md) and [hud-markers.md](hud-markers.md); the
game's states in [game-flow.md](game-flow.md).

## Summary

- Traced: **the GUI system** (`GuiSystem_Ctor` 0x8236FC48, made by
  `Systems_Wire`; `GuiSystem_Activate` 0x8236FF40 from the loading
  states). The engine talks to the movies with **events**: a list of
  named arguments (`GuiEvent_AddArg` 0x823729F0: names up to 47
  characters; `GuiEvent_AddString` 0x82372980: strings up to 95), sent
  with `EventType` set. Events the engine sends from this block:
  - `NewScreenWidth`, `NewScreenHeight`, `NewPixelWidth`,
    `NewPixelHeight`, `NewScreenPositionX/Y` (`Gui_PostScreenResize`
    0x8236E980; Inferred: sent when the screen layout changes);
  - `ControllerInput` with `ButtonPress`, `LeftAnalogX`, `LeftAnalogY`
    (`Gui_PostControllerInput` 0x8236ED28);
  - `TextBufferAddMessage` with `sMessage` (`Gui_PostTextBufferMessage`
    0x8236EC70);
  - `SetAttractModeEnable` with `bEnable` (`Shell_PostAttractMode`
    0x8237E980);
  - `LobbyServerAdded`, `LobbyServerUpdated`, `LobbyServerRemoved` with
    `uKey`, `sName`, `nStatus`, `sMap`, `sContract`, `bFriendlyFire`
    (`Lobby_On*`, 0x8236F248-0x8236FB70; a 1,024-entry hash of 0xEC-byte
    server records, `LobbyList_*`).
- Traced: **the GUI's Lua side** (`GuiLua_*` 0x823747F0-0x82374D00).
  When the module `mrxguibase` is loaded, three functions of it are
  bound: `Run`, `GetEventListTable` and `ProcessEventImmediate`. Two
  natives are registered: `GuiSetDialogBoxMode(player, on)` and
  `GuiSetSupportMenuMode(player, on)` (0x82374DC8, 0x82374E98), which set
  the player's overlay layer (`PlayerSlot_SetOverlayLayer`). Each event
  is turned into a Lua table (`GuiLua_BuildEventTable` 0x82374B48: its
  arguments, plus `uPlayerGuid`).
- Traced: **movies** (`GuiMovie_*` 0x82382EA0-0x82384E48). A movie is
  told the platform on load (`GuiMovie_SendPlatform` 0x823841C8:
  `setPlatform("360")`, `setRegion` "Europe" or "US" by flag 0x82B7C952,
  `setTerritory`) and whether the confirm button is swapped
  (`confirmButtonReversed`, when the setting at 0x82B7C5F8 is 8; Open:
  which setting).
  Held directions **repeat** (`GuiMovie_UpdateKeyRepeat` 0x82384A60,
  re-read 2026-12-12): the button handler (0x82384E48) keeps one
  direction per axis for the arrows (0x25-0x28) and for the letters
  `A` `D` `W` `S`, a press setting it and zeroing its clock, a release
  clearing it only if it is that direction's. Once an axis has been held
  past **0.25 s** (0x820DABDC) the movie gets that key up and down again
  every frame. The right stick's letters and the buttons don't repeat.
- Traced: **fonts** (`GuiFonts_Load` 0x82374168): one of two font
  libraries, `fonts_enext` or `fonts_ru`, chosen by a setting (Open:
  which value picks which), with `Franklin Gothic Medium` as the
  `_normal_font`.
- Traced: **the shell** (`Shell_Update` 0x82378CC8, each frame from
  `Game_FrameUpdate`). It sends the menus' prompts by name. Seen here:
  `serverIncompatible`, `errorCouldNotJoinGame`, `joingameInvite`,
  `restartShell`, `resetShell`, `firstTimeLoad`, `disableSave`,
  `quitgame_invite`, `quitgame_clientkicked`, `quitgame_lostconn`,
  `quitgame_refund`, `hasAutosave`, `hasCorruptedSave`,
  `offlinePlayNotification`, `onlineConnectionLost`, `noonlineaccess`,
  `loadsavedialog`, `overwriteGame`, `saveGame`, `deleteSaveGame`,
  `savepreopnospace`, `saveCompleteContinue`. Online messages are queued,
  **8 at most**, and a message already queued is not queued again
  (`Shell_QueueMessageOnce` 0x8237B4B0). A new save is offered only with
  more than **0x20000** units free on the storage device
  (`Shell_CreateSaveIfSpace` 0x8237D4F0; Open: the unit).
- Traced: **the PDA map's icons** (0x823707F8-0x82372170; earlier named
  the minimap movie here, wrongly: it is the PDA's map, `map.swf` on
  `topbar`'s `_level1`). It binds the clips `_level1.map_mc`,
  `icons_mask_mc`, `insidemap_mc`, `iconsStickyMaster_mc`,
  `iconsMaster_mc`, `crosshair_mc` and the icon header, and keeps up to
  **512 blips** (0x82370BD0). The movie attaches the icons (its `onLoad`)
  but places none: its own placing runs only in its test mode. Each frame
  after the movie's (0x823831F0 -> 0x82371450) the engine places every
  icon (0x823708F8: map position x 0.25, 0x820DABDC, against the inner
  map, times the map's scale; sticky ones held to the window's edge,
  others hidden outside it) and picks the one under the crosshair
  (0x82370EA0, within 225 squared, 0x820F8C1C: `updateHit`, `iconHeader`,
  `clearHit`). Known blips' `UpdateBlip`s stay with the engine; only the
  beacon's and new blips' reach the movie (0x82323E78). Ported in
  `m2-alpha`'s `pda_map`.
- Traced: **a movie's `onLoad`** (the sprite's load event, 0x8273A128):
  event 10 (`onLoad`, names at 0x82B4D1D0) is queued with the sprite's
  first frame's actions (0x82739558) and runs after them, once, so the
  handler that frame sets is the one called. The PDA map sets its own
  there: it attaches the icons, centres on her and sets the pan limits
  (`widthHalf`, `heightHalf`); without it the map showed no icons and its
  pan had no limit.
- Traced: **the GPS line** (`GpsTrail_AddPoint` 0x82388798,
  `Gps_SendLines` 0x82388870). The route is kept as up to **256 points**
  (x, z), laid from the destination end, so the newest is her end. A
  point **less than 30 m** from the last one added is **skipped** (its
  squared distance against 900, 0x820F8C14; corrected 2026-12-12, this
  page said "added only when within 30 m", the inverse). When the list is
  full it shifts by eight, which drops the eight points at the
  destination end (**inferred**; a Xenia run is to check it). The points
  are road polyline points only; neither her place nor the destination
  is added, so the line stops on the road nearest the destination. The
  GPS step (0x82439930) sends it whole to the PDA widget's own movie,
  `topbar` (0x82260278: the widget at +900, a Flash one; not a movie of
  its own named `map`, as the port had it until 2026-12-17): `ClearGPS`
  (0x820D2688), then one `AddGPSLine(start, x1, z1, x2, z2)` (0x820DAD18)
  per pair of neighbouring points, the newest pair first and marked as
  the start, with (x + 35, z + 40) applied; `topbar` passes them to its
  map on `_level1` (`removeGPS`, `GPSsystem`). It then waits **15 s**
  (0x820B7B44) and works the route out and sends it again, changed or
  not, so a map loaded meanwhile gets it. `SetPlayerPDAWidget`
  (0x82321D40), which the scripts call as the PDA opens, calls the sending
  (0x82260278) too, so an opened map does not wait for the step. The
  minimap draws the trail as well (0x82388DC0). The points are the road route's ([road-routes.md](road-routes.md)).
  Open: why 35 and 40. The trail's look on the minimap, and when a new
  route is laid: [gaps/minimap-gps-route.md](gaps/minimap-gps-route.md). **Inferred:** it
  lies over the minimap's movie and under the blips ([gaps/minimap-layers.md](gaps/minimap-layers.md)).
- Traced: **partner tags** (`Hud_AddPartnerTag` 0x823772A0). A partner's
  tag is placed **2 m above** their position, and when they are more than
  **50 m away** (on the ground plane) it shows the distance in whole
  metres.
- Traced: **the alarm message** (`Alarm_ApplyMessage` 0x823976A8). Mode 0
  sets the alarm flag (store 0x83657E5C), 1 clears it, 2 flips it,
  anything higher does nothing; then the object's script gets
  `OnUse(object, on)`. The queue is read with `AlarmQueue_Read`
  0x82397E88 (a reader bit per reader, as in the reader queues). This
  matches the port (`m2-game` `alarm.rs`).
- Traced: **homing targets and airstrikes.**
  - `HomingTarget_Spawn` 0x82390FC0 makes a new object with a homing
    target record and places it.
  - `Gun_UpdateTargetMarker` 0x82391090 (from `Gun_Update`) moves that
    marker to a model node each frame. When the gun's timer passes
    **1.0** it calls the gun's script callback with the marker and adds
    the gun to a set (store 0x83656838).
  - `World_ClampInsideBounds` 0x823953D8 keeps a point inside the world
    box (0x836321FC-0x83632210), shrunk by **1.5 × the object's model
    radius**. Airstrike planes use it (`Airstrike_SpawnPlane`,
    `Airstrike_Flyby`).
- Traced: **trajectory hit test** (`Trajectory_FindFirstHit` 0x82395728).
  It walks a path in **20 steps** (t += 0.05 up to 1) and ray-tests each
  segment, stopping at the first segment that hits a physics body.
- Traced: **debris direction** (`Debris_RandomConeDir` 0x823974D0). It
  takes one of **64 fixed unit vectors** at random (`RandomDir64`
  0x82396AE8, an LCG ×1664525 + 1013904223 seeded 0xC72F1243), turns it
  upward (|y|), and rotates it. `Object_BoxCentreWorld` 0x82396988 gives
  the world centre of an object's physics box.
- Traced: the Flash movies' script interpreter is 0x8270E340. Its
  `delete name` (action 0x3B) first finds the object that has the variable
  (0x826FF440: the scopes from the inside out, then the timeline the script
  runs on, then `_global`) and deletes it there. The contract fanfare ends
  its count-up this way, from inside a function; the port does the same
  (`crates/m2-assets/src/flash/avm1.rs`, `--fanfare-check`).
- The port: it plays the movies itself (`crates/m2-assets/src/flash`). It has the alarm
  flow and the GPS destination events, the GPS road route and its line
  on the map (`gps_route.rs`, 2026-12-12) and the held-direction repeat
  (`pad.rs` `KeyRepeat`); no partner distance tag.

## The rest (recovered code)

- Shell flow: `Shell_ProcessFlowRequests` 0x8237BA08 (new game, join,
  restart and reset of the shell), `Shell_HandleQuitReasons` 0x823797F0,
  `Shell_HandleLoadPrompts` 0x82379D08, the save steps
  (`Shell_BeginSaveOp` 0x8237CEF0, `Shell_FinishSaveOp` 0x8237CC98,
  `Shell_BeginLoad` 0x8237CD98) and the profile list (`AddProfile`,
  `ProfilesComplete`; `Shell_SendProfiles` 0x8237D850).
- HUD text and icons (`HudIcons_*` 0x8237EF60-0x82380358): textures and
  fonts in two 256-entry hashes, drawn by `Hud_DrawIcons` and
  `Hud_DrawTags`.
- Text widgets (`GuiTextWidget_*` 0x8238A098-0x8238F1E8): line breaking,
  measuring, and inline tags written `[0x…]` (`GuiText_ParseInlineTag`
  0x8238EE20), including the support icon `icon_support_fuel`.
- Widgets (`GuiWidget_*` 0x8238F690-0x82390B98): position, colour (a
  colour below 0 is left alone), visibility passed down to children,
  motion.
- The minimap widget (`MinimapWidget_*` 0x823873E0-0x82389408):
  `minimapInitialize`, `currentLocation` and `tetherLocation`.
- The GUI renderer (`GuiRenderer_*` 0x82373D58-0x82374718): 64 movie
  slots, `.gfx` files read through the resource manager.
- Two message queues with readers: 0x83242C20 (`MsgQueue83242C20_Read`
  0x82372310 and its reader functions) and the alarm queue.

## The port today

| What | 360 | Rust |
|---|---|---|
| Alarm message | 0 on, 1 off, 2 flip, then `OnUse` | same (`alarm.rs`) |
| GPS line | 256 points, one under 30 m from the last skipped, road points only, joined by `IntersectionToIntersection` links | ported (`m2-engine` `gps_route.rs`, `m2-alpha` `gps.rs`); on the minimap too, its look there invented |
| Partner tag | 2 m up, distance shown past 50 m | none |
| Menu key repeat | held arrows and left stick letters repeat every frame after 0.25 s | ported for the PDA's movies (`pad.rs` `KeyRepeat`) |
| Airstrike plane placement | clamped to world box less 1.5 × radius | not checked |

## Port checklist

1. Draw the GPS route as a line of up to 256 points, adding a point only
   within 30 m of the last and dropping the oldest eight when full.
2. Put partner tags 2 m above the partner, showing whole metres past 50 m
   on the ground plane.
3. Keep airstrike planes inside the world box shrunk by 1.5 × their
   model radius.
4. In menus, repeat a held stick as arrow keys after 0.25 s.

## Measurement

Coverage: 253 functions newly cited (all named, tag `frontend-2026-12-02`):
9,058 to 9,311 of 38,832 functions (23.33% to 23.98%). Every function of
0x82360000-0x8239FFFF is now cited.

For the port: stand 60 m from a partner and check their tag reads "60"
(360: shown past 50 m), then walk within 50 m (360: no number).

## Still open

- The unit of the 0x20000 free-space check.
- The map offset 35 and 40 in `AddGPSLine`.
- What gun uses `Gun_UpdateTargetMarker` (Inferred: a lock-on launcher).
- The rotation `Debris_RandomConeDir` applies after the table pick.

## Every function (address and name)

0x82366FF8 `UiObj9E60_DeletingDtor`, 0x82367040 `UiObj9E78_DeletingDtor`, 0x823670D8 `UiObj9E90_DeletingDtor`, 0x82367178 `UiObj9EA8_DeletingDtor`, 0x82367210 `UiObj9EC0_DeletingDtor`, 0x82368B58 `Float_Load`, 0x8236B2F0 `UiObj9EF8_DeletingDtor`, 0x8236B338 `UiObj9EE8_DeletingDtor`, 0x8236B5C0 `RefCount14_Release`, 0x8236B630 `RefCount14_DeletingDtorA`, 0x8236B688 `RefCount14_DeletingDtorB`, 0x8236B948 `SoundStreamUi_Open`, 0x8236B9A0 `SoundStreamUi_StopIfPlaying`, 0x8236D6B0 `PlayerSlot_CamRecordValue`, 0x8236D720 `UiHandle3C_Release`, 0x8236D8A0 `UiHandle44_Release`, 0x8236E158 `GfxValue_SetObject`, 0x8236E1A8 `GfxString_InternA`, 0x8236E1F8 `GfxString_InternB`, 0x8236E658 `Gui_FindShellMovie`, 0x8236E790 `Gui_Draw2D`, 0x8236E8B0 `Gui_PostPlayerCountChange`, 0x8236E980 `Gui_PostScreenResize`, 0x8236EC18 `GuiEvent_Free`, 0x8236EC70 `Gui_PostTextBufferMessage`, 0x8236ED28 `Gui_PostControllerInput`, 0x8236EF60 `LobbyListA_Clear`, 0x8236EFB0 `LobbyListB_Clear`, 0x8236F248 `Lobby_OnServerUpdatedByKey`, 0x8236F458 `Lobby_OnServerRemovedByKey`, 0x8236F548 `LobbyListC_Clear`, 0x8236F598 `LobbyListD_Clear`, 0x8236F5E8 `LobbyListE_Clear`, 0x8236F638 `LobbyListF_Clear`, 0x8236F688 `Lobby_OnServerAdded`, 0x8236F940 `Lobby_OnServerUpdated`, 0x8236FB70 `Lobby_OnServerRemovedByName`, 0x8236FC48 `GuiSystem_Ctor`, 0x8236FEF0 `GuiSystem_DeletingDtor`, 0x8236FF40 `GuiSystem_Activate`, 0x8236FFA8 `GuiSystem_Dtor`, 0x823704C0 `LoadingScreen_OnMovieEvent`, 0x82370648 `GuiSystem_ReleaseShellMovie`, 0x823707F8 `Minimap_SetClipVisible`, 0x823708F8 `Minimap_PlaceIcon`, 0x82370BD0 `Minimap_AddBlip`, 0x82370D58 `Minimap_RemoveBlip`, 0x82370EA0 `Minimap_UpdateIcons`, 0x82371258 `Minimap_UpdateBlip`, 0x82371450 `Minimap_UpdateMap`, 0x82371CA8 `Minimap_BindClips`, 0x82372170 `Minimap_Reset`, 0x82372310 `MsgQueue83242C20_Read`, 0x82372488 `MsgQueue83242C20_AddReader`, 0x823724D0 `MsgQueue83242C20_RemoveReader`, 0x823725A8 `LobbyList_FindOrDefault`, 0x82372610 `LobbyList_Insert`, 0x82372680 `StringSet_Add`, 0x82372758 `StringSet_Find`, 0x823727C0 `MsgQueue83242C20_Compact`, 0x82372860 `LobbyList_Remove`, 0x82372980 `GuiEvent_AddString`, 0x823729F0 `GuiEvent_AddArg`, 0x82372A88 `GuiEventList_Push`, 0x82372B18 `GuiEventList_Pop`, 0x82372B90 `GfxFile_DeletingDtor`, 0x82372C18 `GfxFile_Read`, 0x82372DA8 `Res_IsLoaded`, 0x82372E20 `GfxFileOpener_Open`, 0x82372F88 `GfxLoader_CreateForKind`, 0x823731C8 `GfxA41C_DeletingDtorA`, 0x82373210 `GfxState_Ctor`, 0x82373268 `GfxState_DeletingDtorA`, 0x823732C8 `GfxStateC_Ctor`, 0x82373338 `GfxState_DeletingDtorB`, 0x82373398 `GuiRenderer_AddFontScale`, 0x82373480 `Gui_ReallocCopy`, 0x82373548 `Gui_TranslateWideText`, 0x82373500 `GfxA41C_DeletingDtorB`, 0x823736A8 `GfxState_DeletingDtorC`, 0x82373D58 `GuiRenderer_Create`, 0x82373FC8 `GfxState_DeletingDtorD`, 0x82374028 `GfxState_DeletingDtorE`, 0x82374088 `GfxState_DeletingDtorF`, 0x823740E8 `GuiRenderer_ReleaseAllMovies`, 0x82374168 `GuiFonts_Load`, 0x82374410 `GuiRenderer_FlushPending`, 0x823744E0 `GuiRenderer_InstallFontLib`, 0x82374640 `GuiRenderer_RemoveMovie`, 0x82374718 `GuiRenderer_CreateLoaders`, 0x823747F0 `GuiLua_Init`, 0x82374860 `GuiLua_Update`, 0x823749D0 `GuiLua_ProcessEvent`, 0x82374AA0 `GuiLua_RegisterNatives`, 0x82374B48 `GuiLua_BuildEventTable`, 0x82374D00 `GuiLua_BindModuleFns`, 0x82374DC8 `Lua_GuiSetDialogBoxMode`, 0x82374E98 `Lua_GuiSetSupportMenuMode`, 0x82374F68 `GuiA4F4_DeletingDtor`, 0x82376538 `Hud_CopyPlayerSlots`, 0x823772A0 `Hud_AddPartnerTag`, 0x82378B20 `Hud_BlipFind`, 0x82378B88 `Storage_ResetPrompt`, 0x82378C48 `Shell_SetInviteNames`, 0x82378CC8 `Shell_Update`, 0x823797F0 `Shell_HandleQuitReasons`, 0x82379D08 `Shell_HandleLoadPrompts`, 0x8237AF70 `Shell_CheckSignIn`, 0x8237B048 `Shell_OnProfileModeChanged`, 0x8237B150 `Shell_DisableSave`, 0x8237B4B0 `Shell_QueueMessageOnce`, 0x8237B578 `Shell_UnqueueMessage`, 0x8237B8A8 `Shell_CloseOnlineMessage`, 0x8237B940 `Shell_SaveCompleteContinue`, 0x8237B9A8 `Shell_IsBusy`, 0x8237BA08 `Shell_ProcessFlowRequests`, 0x8237CC98 `Shell_FinishSaveOp`, 0x8237CD98 `Shell_BeginLoad`, 0x8237CEF0 `Shell_BeginSaveOp`, 0x8237D4F0 `Shell_CreateSaveIfSpace`, 0x8237D598 `Shell_ParseSaveName`, 0x8237D768 `Options_ParseCommand`, 0x8237D850 `Shell_SendProfiles`, 0x8237E580 `Shell_RemapOnlineCommand`, 0x8237E638 `Shell_AddProfileEntries`, 0x8237E7A0 `Shell_ProfilesComplete`, 0x8237E8A0 `Text_NthWord`, 0x8237E980 `Shell_PostAttractMode`, 0x8237EA48 `Shell_HandleGoTo`, 0x8237EB78 `HudIconBase_DeletingDtorA`, 0x8237EBC0 `HudIconTex_DeletingDtor`, 0x8237EC58 `HudIconBase_DeletingDtorB`, 0x8237ECA0 `HudFontBase_DeletingDtorA`, 0x8237EF60 `HudIcons_DrawIcon`, 0x8237F0A0 `HudIcons_DrawLabel`, 0x8237F170 `HudFontBase_DeletingDtorB`, 0x8237F1B8 `HudIcons_DrawText`, 0x8237F298 `HudIcons_Update`, 0x8237F378 `Gui_RunFrameLists`, 0x8237F448 `HudIcons_Ctor`, 0x8237F588 `HudIcons_Reset`, 0x8237F780 `HudIcons_DrawBatch`, 0x8237F880 `HudIcons_DrawString`, 0x8237FA08 `HudIcons_LoadPending`, 0x8237FE98 `HudIcons_HasTexture`, 0x8237FF10 `HudIcons_HasFont`, 0x8237FF90 `HudIcons_NewFontRun`, 0x82380060 `HudFont_DeletingDtor`, 0x823800D8 `HudIcons_TextureSlot`, 0x82380140 `HudIcons_FontSlot`, 0x823801A8 `HudIcons_RemoveTexture`, 0x823802B8 `IntrusiveList_Clear`, 0x82380358 `HudIcons_InitLists`, 0x82381338 `GuiMovieQueue_Flush`, 0x82381488 `GuiMovieQueue_Grow`, 0x82381CC8 `Marker_GetRecord20`, 0x82382410 `MarkerRec_Free`, 0x82382470 `Marker_FindForObject`, 0x82382C20 `CompTable_RuntimeObjectiveMarker_Erase`, 0x82382D00 `GfxValue_Get`, 0x82382EA0 `GuiMovie_DeletingDtor`, 0x82382EF0 `GuiMovie_Dtor`, 0x82382F80 `GuiMovie_Unload`, 0x823830A0 `GuiMovie_Advance`, 0x823831F0 `GuiMovie_Update`, 0x82383530 `GuiMovie_SetViewport`, 0x823836D8 `GfxViewParams_Copy`, 0x82383CF0 `GfxViewParams_DeletingDtor`, 0x82383D38 `GuiMovie_SetActive`, 0x82383E00 `GuiMovie_SetFocus`, 0x82383ED0 `GuiMovie_SetPaused`, 0x823841C8 `GuiMovie_SendPlatform`, 0x82384550 `GuiMovie_FireUnloadCallback`, 0x823845B0 `GuiMovie_SendButtonLayout`, 0x823847E0 `GuiMovie_PostSticks`, 0x82384A60 `GuiMovie_UpdateKeyRepeat`, 0x82384E48 `GuiMovie_OnPadButton`, 0x823853A8 `HudIcons_ReleaseTexture`, 0x82385520 `GuiPanel_DeletingDtor`, 0x82385B48 `GuiPanel_Animate`, 0x823863F8 `GuiTextBox_Draw`, 0x82386798 `GuiACC4_DeletingDtorA`, 0x82386AC8 `GuiACC4_DeletingDtorB`, 0x823873E0 `MinimapWidget_DeletingDtor`, 0x82387540 `MinimapWidget_Dtor`, 0x82387698 `MinimapWidget_Init`, 0x823877C8 `MinimapWidget_SetBounds`, 0x82387E78 `MinimapWidget_DrawOverlay`, 0x82387F30 `MinimapWidget_Update`, 0x82388420 `MinimapWidget_MarkIconsDirty`, 0x82388798 `GpsTrail_AddPoint`, 0x82388870 `Gps_SendLines`, 0x823889F8 `GpsTrail_DistanceToEnd`, 0x82388BC0 `MinimapWidget_RotatePlayerIcon`, 0x82388DC0 `MinimapWidget_DrawTrail`, 0x82389090 `Minimap_WorldToMap`, 0x823891E0 `Minimap_UpdateTether`, 0x82389408 `MinimapWidget_RemoveIcon`, 0x82389540 `GuiButton_FireCallback`, 0x82389A00 `GuiButton_Dtor`, 0x82389A88 `GuiWidgetE18_DeletingDtor`, 0x82389AE8 `GuiCounter_Animate`, 0x82389E70 `GuiWidget_GetTint`, 0x8238A098 `GuiTextWidget_DeletingDtor`, 0x8238A0E8 `GuiTextWidget_Dtor`, 0x8238A1C8 `GuiTextWidget_SetRect`, 0x8238A390 `GuiTextWidget_Width`, 0x8238A4A8 `GuiTextWidget_Height`, 0x8238B1A8 `GuiTextWidget_Relayout`, 0x8238B320 `GuiTextWidget_ReplaceText`, 0x8238B830 `GuiTextWidget_BuildLines`, 0x8238BF70 `GuiText_MeasureRun`, 0x8238C0A8 `GuiText_MeasureWord`, 0x8238C1D8 `GuiText_TokenLength`, 0x8238C2B8 `GuiTextLine_New`, 0x8238C358 `GuiTextWidget_BuildGlyphs`, 0x8238EE20 `GuiText_ParseInlineTag`, 0x8238EFD8 `GuiText_InlineTagLength`, 0x8238F1E8 `GuiTextWidget_Metric`, 0x8238F690 `GuiWidget_DeletingDtor`, 0x8238F6E0 `GuiWidget_Dtor`, 0x8238F7D0 `GuiWidget_Update`, 0x8238F8C0 `GuiWidget_MoveBy`, 0x8238F9F8 `GuiWidget_MoveTo`, 0x8238FB10 `GuiWidget_SetRect`, 0x8238FE08 `GuiWidget_SetColour`, 0x8238FEC8 `GuiWidget_AddColour`, 0x8238FF70 `GuiWidget_SetVisible`, 0x82390450 `GuiWidget_IsInteractive`, 0x82390968 `GuiWidget_TickMotion`, 0x82390B98 `GuiWidget_FitToRect`, 0x82390FC0 `HomingTarget_Spawn`, 0x82391090 `Gun_UpdateTargetMarker`, 0x823953D8 `World_ClampInsideBounds`, 0x82395728 `Trajectory_FindFirstHit`, 0x823959D0 `Ordnance_ProbeBodyParts`, 0x82395C50 `CompTable_HomingTarget_Insert`, 0x82395CB8 `CompTable_RuntimeAirstrikeProjectile_Insert`, 0x82395D20 `CompTable_RuntimeAirstrikeAirplane_Insert`, 0x82395DF0 `BodyList_AddWithAttached`, 0x82395EB0 `BodyList_CollectAttached`, 0x82395F98 `Gui_FrameEnd`, 0x82395FE8 `SmallObjB40C_DeletingDtor`, 0x82396030 `AtmoB3F0_DeletingDtor`, 0x82396158 `Players_UpdatePda`, 0x82396678 `FrameLists_Reset`, 0x82396988 `Object_BoxCentreWorld`, 0x82396AE8 `RandomDir64`, 0x823974D0 `Debris_RandomConeDir`, 0x823975F0 `AtmoB41C_DeletingDtor`, 0x823976A8 `Alarm_ApplyMessage`, 0x82397E88 `AlarmQueue_Read`, 0x82397FE0 `AlarmQueue_RemoveReader`.
