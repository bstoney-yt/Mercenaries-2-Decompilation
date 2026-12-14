# Lua natives: what each handler calls

[lua-natives.md](lua-natives.md) lists every native the 360 gives the
scripts, with its handler, what the port does with it, and how often the
shipped scripts call it. This page adds what each handler calls in the
engine, so a port of a native can start from the right engine function.
The full map is the tab-separated file
[lua-native-calls.tsv](lua-native-calls.tsv), one row per native (1,020
rows).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
in the project's Ghidra database (2026-12-02, tag `luabind-2026-12-02`
for the helpers below).

## How the map was made

- The natives, their handlers, the port status and the script counts are
  the audit's (main at 6dc8f949; see lua-natives.md).
- Each handler's direct calls come from the program's call graph (every
  `bl` in the handler). (Traced)
- Calls into the binding layer are counted in `helper_calls` but not
  listed. That covers the Lua API (0x827D0000 to 0x827EFFFF), the
  argument readers and result writers (0x82306F00 to 0x82309FFF and the
  helpers below), the component store's generic lookups (`CompStore_*`),
  and the C runtime and vector maths (0x82855000 to 0x8286FFFF). The rest
  go in `engine_calls`, named where Ghidra has a name.
- A handler can reach the engine through a virtual call or a component
  record it reads itself. Those don't show as calls: 382 handlers that are
  not empty call only binding helpers. Their work is reading or writing
  records, or calling through vtables.

Columns: `native`, `handler`, `handler_name`, `port` (implemented,
stubbed, noop, missing), `script_sites`, `scripts`, `helper_calls`,
`engine_calls`.

## The binding helpers

Every handler takes a small context whose first word is the Lua state.
It reads its arguments with the readers and answers through the writers.
Each writer checks for stack room and returns 1 result. The Lua functions
are standard Lua API calls, identified by structure (Inferred). This Lua
stores numbers as 32-bit floats (type tag 3) and object guids as light
userdata (tag 2).

| Helper | Address | Natives using it | What |
|---|---|---|---|
| `ScriptRet_PushNil` | 0x82206F20 | 667 | Answer nil |
| `ScriptArg_Guid` | 0x82308A80 | 353 | Argument as an object guid (userdata, or 0 when allowed) |
| `ScriptRet_PushBool` | 0x8220D528 | 243 | Answer a boolean |
| `ScriptArg_Float` | 0x823082B8 | 183 | Argument as a float |
| `ScriptArg_Bool` | 0x82308230 | 158 | Argument as a boolean (nil reads false) |
| `ScriptArg_Hash` | 0x82308518 | 145 | String argument, name-hashed (`NameHash` 0x82855718) |
| `lua_checkstack` | 0x827DED18 | 130 | Stack room (limit 0x800 slots) |
| `ScriptArg_Int` | 0x82308320 | 113 | Argument as an integer |
| `ScriptArg_LightUserdata` | 0x823089B8 | 108 | Argument as light userdata only |
| `lua_pushboolean` | 0x827DFAC8 | 105 | |
| `ScriptArg_String` | 0x823084A8 | 85 | Argument as a string |
| `ScriptRet_PushGuid` | 0x82205030 | 60 | Answer a guid, or nil for 0 |
| `ScriptArg_Vec3` | 0x82308620 | 52 | Three number arguments |
| `ScriptRef_Release` | 0x82307088 | 43 | Release a registry reference |
| `ScriptRet_PushInt`, `ScriptRet_PushNumber` | 0x82206E50, 0x822D1F78 | 41, 41 | Answer a number |
| `ScriptArg_Table` | 0x82308B90 | 35 | Table argument |
| `ScriptArg_Userdata` | 0x82308938 | 30 | Argument as light or full userdata |
| `ScriptTable_ReadGuid` | 0x82307928 | 17 | Guid from a table field (Inferred) |
| `ScriptArg_CallbackRef`, `ScriptArg_Callback` | 0x82308D58, 0x82308E90 | 16, 11 | Function argument (and optional table) kept as registry references |
| `ScriptArg_IsValidIndex` | 0x82251F58 | 12 | Index is on the stack or a pseudo-index |
| `ScriptArg_Vec2` | 0x82308578 | 8 | Two number arguments |

The Lua API functions named this round:

- `lua_gettop` 0x827DEE70
- `lua_type` 0x827DF138
- `lua_isnumber` 0x827DF1F0
- `lua_isstring` 0x827DF238
- `lua_tonumber` 0x827DF3C0
- `lua_toboolean` 0x827DF478
- `lua_tolstring` 0x827DF4D0
- `lua_touserdata` 0x827DF650
- `lua_pushnil` 0x827DF798
- `lua_pushnumber` 0x827DF7B8
- `lua_pushstring` 0x827DF878
- `lua_pushlightuserdata` 0x827DFAF8

C runtime: `CRT_snprintf` 0x8285D7C8, `CRT_strncpy` 0x8285DCB8 and
`CRT_tolower` 0x8285FBD0.

## By library

Natives, how many the shipped scripts call, total call sites in the
scripts, and how many handlers call into the engine directly:

| Library | Natives | Used by scripts | Script call sites | With engine calls |
|---|---|---|---|---|
| `Pg` | 80 | 52 | 2,013 | 57 |
| `Debug` | 6 | 3 | 1,730 | 0 |
| `Event` | 4 | 4 | 1,255 | 4 |
| `Object` | 87 | 67 | 1,132 | 70 |
| `Player` | 107 | 81 | 1,099 | 46 |
| `Sys` | 62 | 47 | 825 | 12 |
| `Net` | 92 | 79 | 653 | 60 |
| `Ai` | 66 | 28 | 303 | 40 |
| `Vehicle` | 40 | 34 | 300 | 34 |
| `Graphics` | 75 | 38 | 289 | 27 |
| `Sound` | 88 | 51 | 281 | 45 |
| `math` | 17 | 13 | 263 | 5 |
| `Human` | 30 | 25 | 221 | 24 |
| `_GuiInternal` | 109 | 107 | 136 | 64 |
| `Gui` | 36 | 21 | 101 | 19 |
| `String` | 1 | 1 | 88 | 1 |
| `Airstrike` | 12 | 10 | 68 | 11 |
| `ObjectFilter` | 16 | 9 | 59 | 12 |
| `ObjectState` | 9 | 5 | 31 | 7 |
| `VO` | 11 | 7 | 28 | 10 |
| `Camera` | 14 | 10 | 27 | 5 |
| `Weapon` | 9 | 3 | 12 | 2 |
| `Animation` | 6 | 4 | 11 | 5 |
| `Report` | 5 | 5 | 8 | 3 |
| `Junk` | 24 | 5 | 6 | 7 |
| `Table` | 2 | 2 | 2 | 1 |
| `Disguise` | 1 | 1 | 1 | 0 |
| `FactionZone` | 1 | 1 | 1 | 0 |
| `Movie` | 4 | 0 | 0 | 4 |
| `_SYS` | 6 | 0 | 0 | 4 |

## The gaps the scripts use, with their engine calls

These are the natives the port stubs or lacks and the shipped scripts
call, most-called first. For each one, the right-hand column is where to
start porting.

| Native | Handler | Port | Script sites | Engine calls |
|---|---|---|---|---|
| `Sys.ToStringL` | 0x82344170 | implemented | 666 | only binding helpers |
| `Graphics.Atmosphere.SetValue` | 0x82318E40 | implemented | 109 | 0x8224FF18 |
| `Graphics.Atmosphere.SetColorValue` | 0x82318FA0 | implemented | 78 | 0x82251298 |
| `Gui._MarkerRemove` | 0x8231BB20 | stubbed | 26 | 0x82382280 |
| `Graphics.Atmosphere.Begin` | 0x82319248 | implemented | 11 | 0x8224CF08 |
| `Graphics.Atmosphere.End` | 0x82319288 | implemented | 11 | 0x8224D650; 0x8224E440; 0x8224E500; 0x8224FF18 |
| `Gui._MarkerAdd` | 0x8231AEE8 | stubbed | 11 | 0x823815D8 |
| `Gui._MarkerAddDisc` | 0x8231B410 | stubbed | 5 | 0x823817E0 |
| `Net.ConnectToServer` | 0x82328920 | stubbed | 5 | OnlineQueue_Post 0x822136D0 |
| `Graphics.Atmosphere.GetValue` | 0x82318DA0 | implemented | 3 | 0x8224F5D0 |
| `Gui._MarkerAdd3D` | 0x8231B5A8 | stubbed | 3 | 0x823815D8; 0x823F8370 |
| `Gui._MarkerPulse` | 0x8231BB88 | stubbed | 3 | 0x82381EB0 |
| `Graphics.GetShadowBaseDistance` | 0x823180A0 | implemented | 2 | only binding helpers |
| `Graphics.Monochrome.SetGradient` | 0x8231A1E0 | implemented | 2 | 0x821F6D60 |
| `Gui.FindGuiLocation` | 0x8231ABA8 | stubbed | 2 | 0x82182FF8; 0x82184598; 0x821B9CF8; 0x823F8370 |
| `Net.EnterLobby` | 0x82328830 | stubbed | 2 | OnlineQueue_Post 0x822136D0 |
| `Net.GetHostName` | 0x823286C0 | stubbed | 2 | only binding helpers |
| `Net.StartServer` | 0x82328AA0 | stubbed | 2 | OnlineQueue_Post 0x822136D0; 0x82447128 |
| `Net.Stop` | 0x82328BC8 | stubbed | 2 | OnlineQueue_Post 0x822136D0 |
| `Ai.DefaultGoal` | 0x82310190 | implemented | 1 | 0x822D0108; 0x822D6510; 0x822D6648; 0x822F8FA0; 0x8230CC50; 0x8230F920; 0x8230FF60 |
| `Ai.GetState` | 0x82311608 | implemented | 1 | 0x822F8FA0; 0x8230FF60 |
| `Graphics.Atmosphere.SetAmbientColor` | 0x82319648 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetAmbientCube` | 0x823196E0 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetBetaMieMultiplier` | 0x82319A38 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetBetaRayMultiplier` | 0x823199A8 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetExtinctionMultiplier` | 0x82319918 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetHenyeyGreensteinConst` | 0x82319AC8 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetInscatteringMultiplier` | 0x82319888 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetLightIntensity` | 0x82319488 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetTime` | 0x82319368 | implemented | 1 | only binding helpers |
| `Graphics.Atmosphere.SetTimeSpeed` | 0x823193F8 | implemented | 1 | only binding helpers |
| `Gui.OnShellLoaded` | 0x8231C598 | stubbed | 1 | 0x8237B1F8 |
| `Gui._MarkerAddOld` | 0x8231B828 | stubbed | 1 | 0x823815D8 |
| `Gui._MarkerAddTripwire` | 0x8231B230 | stubbed | 1 | 0x82381970 |
| `Gui._MarkerHaltPulse` | 0x8231BC90 | stubbed | 1 | 0x82382068 |
| `Human.Scrub` | 0x823258F8 | implemented | 1 | 0x822567D0 |
| `Net.ApplyCachedFactionRelations` | 0x8232B210 | stubbed | 1 | 0x824A0598 |
| `Net.EnterFriendsLobby` | 0x82328728 | stubbed | 1 | OnlineQueue_Post 0x822136D0 |
| `Net.ExitFriendsLobby` | 0x823287B8 | stubbed | 1 | OnlineQueue_Post 0x822136D0 |
| `Net.SendEvent_TeleportPlayerToHardPoint` | 0x82329D20 | stubbed | 1 | 0x8223B630; 0x823F8370; 0x8241E3D0; 0x8249D9A0 |
| `Object.AddQualityRef` | 0x82333050 | ported (`script_shell.rs`; props read the held model at that level) | 1 | 0x82306EB8; ResReq_Submit 0x82847810; ResReq_SetAsset 0x828478A8; ResReq_SetLevel 0x82847968 |
| `Pg.AchievementIsGranted` | 0x82338E50 | implemented | 1 | only binding helpers |
| `Pg.ResetSingletonDone` | 0x82335B80 | implemented | 1 | only binding helpers |
| `Player.SetAvailableCostumes` | 0x8233FD00 | implemented | 1 | only binding helpers |
| `Sys.GetShellCode` | 0x82346310 | stubbed | 1 | 0x82446968 |
| `Sys.StartSingleplayer` | 0x82344850 | stubbed | 1 | 0x8220D848 |
| `_GuiInternal.MinimapAnimateObjectiveAlpha` | 0x823213F0 | stubbed | 1 | 0x823870A8; 0x82388B58 |
| `_GuiInternal.MinimapAnimateObjectiveSize` | 0x82321168 | stubbed | 1 | 0x823870A8; 0x82388B58 |
| `_GuiInternal.MinimapAnimateObjectiveSonar` | 0x82321638 | stubbed | 1 | 0x82386B10; 0x823870A8; 0x82388B58 |
| `_GuiInternal.MinimapUnanimateObjective` | 0x823219D8 | stubbed | 1 | 0x82387038; 0x823870A8; 0x82388B58 |

Notes:

- `Sys.ToStringL` is the scripts' `tostring`, and is pure Lua work. Ported
  (see [lua-natives.md](lua-natives.md)).
- The `Graphics.Atmosphere` rows are covered in
  [atmosphere.md](atmosphere.md).
- The `Net` rows post to the online queue (`OnlineQueue_Post`
  0x822136D0) and only matter for co-op.

## Open

- Calls through vtables and function pointers inside handlers are not in
  the map. For handlers with no engine calls, read the handler.
- Most callees have no name yet; the map gives their addresses.
