# Lua natives: what the 360 registers and what the port answers

This page lists every native function the 360 program gives the scripts,
marks what the port does with each one, and ranks the gaps by how often
the shipped scripts call them. It is meant to drive porting work: start at
the top of [the ranked list](#gaps-the-scripts-call).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Measured 2026-12-02 against
`main` at 6dc8f949.

## Where the list comes from

`Script_OpenLibs` (0x8230B3B0, see [script-host.md](script-host.md))
registers the libraries from a table at 0x82DE8680. Traced:

- Each entry is 12 bytes: the library's name, its function list, and an
  optional line of Lua run after the library is made. The table ends with
  an empty entry. There are **30 libraries**.
- Each function list is 8-byte pairs, a name and a function address,
  ending with a null name.
- A pair whose address is 0xFFFFFFFF opens a sub-table named by the pair
  (`Graphics.Atmosphere`, `Human.Inventory`), and 0xFFFFFFFE closes it.
  `Human` has one sub-table, `Graphics` ten.
- That gives **1,020 natives** at 957 distinct addresses. 59 natives
  share one empty function, 0x828280B0 (`script_noops.rs` already
  lists them; the count agrees). A few others share code, such as
  `VO.Pause` and `VO.Unpause`.
- Some libraries' Lua lines make aliases the scripts use instead of the
  native's own name:
  - `tostring` is `Sys.ToStringL`, and the old one is kept as `_tostring`;
  - `help` and `StringToGuid` are from `Sys`;
  - `GetGuidByName` and `GetAllGuidsByName` are from `Pg`;
  - `ASSERT` is `Debug.Assert`, and `print` is `Debug.Printf`;
  - `Math` is `math`;
  - `Marker.*` are `Gui._Marker*`;
  - `import`, `inherit`, `dynamic_import` and `dynamic_remove` are Lua
    wrappers around `_SYS._IMPORT` and the others.
  - `Pg` also defines the `Controller` button table, `VO` its priority
    constants, `ObjectFilter` the filters' metatable, and `_GuiInternal`
    `nVersion = 2`.

There are 30 libraries, not the 26 that `examples/natives.rs` checks.
That example's list has `Controller`, `Hud`, `Marker`, `Munitions` and
`Pda`, which are tables the scripts or the port make, not native
libraries. It is missing `_SYS`, `_GuiInternal`, `Junk`, `Movie`,
`Animation`, `Table`, `Report`, `Disguise` and `FactionZone`.

## How the port side was measured

The example `crates/m2-game/examples/lua_natives.rs` reads every
compiled script in `vz.wad` (645 scripts). It counts the call sites for
each native, aliases included. Then it builds the headless mission's
script state and reads each native's path without metatables:

| Status | Meaning |
|---|---|
| impl | The port writes a function for it. This says nothing about how faithful that function is. |
| no-op | One of the 59 natives the 360 leaves empty; the port answers nothing too. |
| alias | The port writes only the alias the scripts use (its own `tostring`, `import`, `Marker`). |
| stub | Its library is in the port, but this member is not written, so the stub metatable answers nil. |
| missing | The library or sub-table itself is not in the port. |

"Calls" are call sites and scripts, whether that code runs or not.
Limits, all making the counts low, never high:

- A call through a local copy of a library is not seen.
- A call through an object filter's methods (`filter:Method()`, through
  `_OFMETATABLE`) is not seen. So the `ObjectFilter` stubs below may be
  called even where the count is 0.
- Calls through `import` and the other loaders are not counted, so the
  `_SYS` rows show `loader`.

The status of the 15 alias rows was read from the port's source
(`script.rs` for the loaders, `hud.rs` for `Marker`). The port's
`tostring` is `Sys.ToStringL` (`api.rs`), with Lua's own kept as
`_tostring`. From the 360 code (0x82344170): with no argument it gives
`""`; a value that is not a table goes to `_tostring`; a table gives one
line `"<key> - <value>\n"` per pair, each through `_tostring` and each
put in front of the lines before it, or `"(empty)"`. So guids and
vectors print as `_tostring` prints them.

To run it again: build the native list as above into a TSV of path and
address, then

```text
cargo run --release -p m2-game --example lua_natives -- <vz.wad> <natives.tsv>
```

## Summary

| Library | Entry | Natives | impl | no-op | alias | stub | missing |
|---|---|---:|---:|---:|---:|---:|---:|
| `_SYS` | 0x82DE8680 | 6 | 0 | 0 | 6 | 0 | 0 |
| `Sys` | 0x82DE868C | 62 | 51 | 1 | 1 | 9 | 0 |
| `Pg` | 0x82DE8698 | 80 | 50 | 2 | 0 | 28 | 0 |
| `Object` | 0x82DE86A4 | 87 | 69 | 0 | 0 | 18 | 0 |
| `Player` | 0x82DE86B0 | 107 | 81 | 0 | 0 | 26 | 0 |
| `Event` | 0x82DE86BC | 4 | 4 | 0 | 0 | 0 | 0 |
| `Ai` | 0x82DE86C8 | 66 | 24 | 18 | 0 | 24 | 0 |
| `Human` | 0x82DE86D4 | 30 | 24 | 0 | 0 | 6 | 0 |
| `Debug` | 0x82DE86E0 | 6 | 0 | 6 | 0 | 0 | 0 |
| `Vehicle` | 0x82DE86EC | 40 | 40 | 0 | 0 | 0 | 0 |
| `Airstrike` | 0x82DE86F8 | 12 | 10 | 0 | 0 | 2 | 0 |
| `Gui` | 0x82DE8704 | 36 | 14 | 1 | 8 | 13 | 0 |
| `_GuiInternal` | 0x82DE8710 | 109 | 103 | 0 | 0 | 6 | 0 |
| `Graphics` | 0x82DE871C | 75 | 23 | 3 | 0 | 46 | 3 |
| `Sound` | 0x82DE8728 | 88 | 79 | 9 | 0 | 0 | 0 |
| `ObjectFilter` | 0x82DE8734 | 16 | 9 | 0 | 0 | 7 | 0 |
| `Net` | 0x82DE8740 | 92 | 75 | 2 | 0 | 15 | 0 |
| `math` | 0x82DE874C | 17 | 17 | 0 | 0 | 0 | 0 |
| `Camera` | 0x82DE8758 | 14 | 11 | 0 | 0 | 3 | 0 |
| `Junk` | 0x82DE8764 | 24 | 4 | 15 | 0 | 5 | 0 |
| `ObjectState` | 0x82DE8770 | 9 | 5 | 2 | 0 | 2 | 0 |
| `Movie` | 0x82DE877C | 4 | 0 | 0 | 0 | 0 | 4 |
| `Animation` | 0x82DE8788 | 6 | 4 | 0 | 0 | 2 | 0 |
| `VO` | 0x82DE8794 | 11 | 11 | 0 | 0 | 0 | 0 |
| `Weapon` | 0x82DE87A0 | 9 | 3 | 0 | 0 | 6 | 0 |
| `String` | 0x82DE87AC | 1 | 1 | 0 | 0 | 0 | 0 |
| `Table` | 0x82DE87B8 | 2 | 2 | 0 | 0 | 0 | 0 |
| `Report` | 0x82DE87C4 | 5 | 5 | 0 | 0 | 0 | 0 |
| `Disguise` | 0x82DE87D0 | 1 | 1 | 0 | 0 | 0 | 0 |
| `FactionZone` | 0x82DE87DC | 1 | 1 | 0 | 0 | 0 | 0 |
| **All** | | **1020** | **721** | **59** | **15** | **218** | **7** |

The scripts make 10,943 call sites to natives (loaders aside):

- 8,218 reach a native the port writes;
- 717 go through an alias the port writes (666 of them are `tostring`);
- 1,749 reach one of the 59 natives the 360 also leaves empty (1,675 of
  them are `print`);
- **259 call sites, to 41 natives, reach nothing.** These are the gaps,
  ranked below.

## Gaps the scripts call

Ranked by call sites, then by scripts.

| Rank | Native | Address | Status | Call sites | Scripts |
|---:|---|---|---|---:|---:|
| 1 | `Graphics.Atmosphere.SetValue` | 0x82318E40 | impl | 109 | 9 |
| 2 | `Graphics.Atmosphere.SetColorValue` | 0x82318FA0 | impl | 78 | 8 |
| 3 | `Graphics.Atmosphere.Begin` | 0x82319248 | impl | 11 | 10 |
| 4 | `Graphics.Atmosphere.End` | 0x82319288 | impl | 11 | 10 |
| 5 | `Net.ConnectToServer` | 0x82328920 | stub | 5 | 2 |
| 6 | `Graphics.Atmosphere.GetValue` | 0x82318DA0 | impl | 3 | 1 |
| 7 | `Gui.FindGuiLocation` | 0x8231ABA8 | stub | 2 | 2 |
| 8 | `Net.EnterLobby` | 0x82328830 | stub | 2 | 2 |
| 9 | `Net.GetHostName` | 0x823286C0 | stub | 2 | 2 |
| 10 | `Net.StartServer` | 0x82328AA0 | stub | 2 | 2 |
| 11 | `Graphics.GetShadowBaseDistance` | 0x823180A0 | impl | 2 | 1 |
| 12 | `Graphics.Monochrome.SetGradient` | 0x8231A1E0 | impl | 2 | 1 |
| 13 | `Net.Stop` | 0x82328BC8 | stub | 2 | 1 |
| 14 | `Ai.DefaultGoal` | 0x82310190 | impl | 1 | 1 |
| 15 | `Ai.GetState` | 0x82311608 | impl | 1 | 1 |
| 16 | `Graphics.Atmosphere.SetAmbientColor` | 0x82319648 | impl | 1 | 1 |
| 17 | `Graphics.Atmosphere.SetAmbientCube` | 0x823196E0 | impl | 1 | 1 |
| 18 | `Graphics.Atmosphere.SetBetaMieMultiplier` | 0x82319A38 | impl | 1 | 1 |
| 19 | `Graphics.Atmosphere.SetBetaRayMultiplier` | 0x823199A8 | impl | 1 | 1 |
| 20 | `Graphics.Atmosphere.SetExtinctionMultiplier` | 0x82319918 | impl | 1 | 1 |
| 21 | `Graphics.Atmosphere.SetHenyeyGreensteinConst` | 0x82319AC8 | impl | 1 | 1 |
| 22 | `Graphics.Atmosphere.SetInscatteringMultiplier` | 0x82319888 | impl | 1 | 1 |
| 23 | `Graphics.Atmosphere.SetLightIntensity` | 0x82319488 | impl | 1 | 1 |
| 24 | `Graphics.Atmosphere.SetTime` | 0x82319368 | impl | 1 | 1 |
| 25 | `Graphics.Atmosphere.SetTimeSpeed` | 0x823193F8 | impl | 1 | 1 |
| 26 | `Gui.OnShellLoaded` | 0x8231C598 | stub | 1 | 1 |
| 27 | `Human.Scrub` | 0x823258F8 | impl | 1 | 1 |
| 28 | `Net.ApplyCachedFactionRelations` | 0x8232B210 | stub | 1 | 1 |
| 29 | `Net.EnterFriendsLobby` | 0x82328728 | stub | 1 | 1 |
| 30 | `Net.ExitFriendsLobby` | 0x823287B8 | stub | 1 | 1 |
| 31 | `Net.SendEvent_TeleportPlayerToHardPoint` | 0x82329D20 | stub | 1 | 1 |
| 32 | `Object.AddQualityRef` | 0x82333050 | impl | 1 | 1 |
| 33 | `Pg.AchievementIsGranted` | 0x82338E50 | impl | 1 | 1 |
| 34 | `Pg.ResetSingletonDone` | 0x82335B80 | impl | 1 | 1 |
| 35 | `Player.SetAvailableCostumes` | 0x8233FD00 | impl | 1 | 1 |
| 36 | `Sys.GetShellCode` | 0x82346310 | stub | 1 | 1 |
| 37 | `Sys.StartSingleplayer` | 0x82344850 | stub | 1 | 1 |
| 38 | `_GuiInternal.MinimapAnimateObjectiveAlpha` | 0x823213F0 | stub | 1 | 1 |
| 39 | `_GuiInternal.MinimapAnimateObjectiveSize` | 0x82321168 | stub | 1 | 1 |
| 40 | `_GuiInternal.MinimapAnimateObjectiveSonar` | 0x82321638 | stub | 1 | 1 |
| 41 | `_GuiInternal.MinimapUnanimateObjective` | 0x823219D8 | stub | 1 | 1 |

A native the port doesn't have says so when a script first calls it, once:
`script: unported native Net.Foo called from MrxUtil:506` (stderr).

What the ranking says:

1. **`Graphics.Atmosphere`: ported** (2026-12-11, from the 360 code;
   `m2-game`'s `atmosphere_natives.rs`). `Begin` (0x82319248) copies
   the light now into a scratch record. `SetValue`/`SetIntValue`
   (0x82318E40) and `SetColorValue` (0x82318FA0) write it only inside a
   block. `GetValue` (0x82318DA0) reads it back. `End(t)` (0x82319288)
   eases the light there over `t` seconds, and `fTimeRestore` eases it
   back. `m2-alpha` lays that over the region's light (`AtmosphereMix::
   script`) and tells the scripts each tick the light now and whether
   it is easing (`IsInterpolating`; inferred from the manager's
   change-running flag). The hijack's contrast change runs as the 360's.
   `SetTime`, `SetTimeSpeed`, `SetLightIntensity`, the five scatter
   setters, `SetAmbientColor` and `SetAmbientCube` keep nothing. Their
   only caller is `MrxBootstrap`'s default light for a level other than
   `vz`, which the shipped game never runs.
2. **Online play.** `Net.ConnectToServer`, `StartServer`, `Stop`,
   `EnterLobby`, `GetHostName`, the friends lobby,
   `ApplyCachedFactionRelations` and `SendEvent_TeleportPlayerToHardPoint`
   have 17 sites. **Left as stubs on purpose**: they are online and
   co-op only. Single-player play does call
   `SendEvent_TeleportPlayerToHardPoint` (`MrxUtil`'s hero teleport, in
   the HQ briefings), and the hero still reaches the hard point by the
   scripts' own move (play log, 2026-12-24).
3. **Radar objective animation.** The four `_GuiInternal.Minimap*Objective*`
   natives are called only by `MrxGuiBase`'s minimap widget, which the
   HUD's interface reaches from `Hud.Radar`. The port answers one level up:
   `hud.rs` writes `Hud.Radar:AnimateObjectiveSize`, `...Alpha`,
   `...Sonar` and `:UnanimateObjective` over `radar_anim.rs`, which cites
   these four natives. Nothing is left to port. See
   [Front end and radar](#front-end-and-radar).
4. **Front end.** `Gui.OnShellLoaded`, `Gui.FindGuiLocation`,
   `Sys.GetShellCode`, `Sys.StartSingleplayer` and
   `Player.SetAvailableCostumes` belong to the UI thread's front end;
   mapped in [Front end and radar](#front-end-and-radar).
   `Pg.AchievementIsGranted` is pure logic, so it is ported
   (`ported_sys.rs`, over `AchievementAddCount`'s counters).
5. **One-offs in play.** Four are ported in `m2-game`'s
   `ported_play.rs` (2026-12-11, from the 360 code):
   - `Ai.GetState{AIGuid, State}` answers the mind's state bit. The
     mind's setter (0x822D7800) knows 15 states by name hash, each a bit
     of its flag word (+0xC): the `AiBehavior` fields, `Vip`, `NoCover`
     and three unnamed. Any other name answers false. The port answers
     `Ai.SetState`'s value first, else the template's `AiBehavior`
     switch (inferred: same names). The `outpost` rushers skip those
     with `NoCapture` (37 of the 215 `AiBehavior` templates).
     `m2-alpha` now applies `Ai.SetState`'s switches to its people
     (`People::set_ai_state`), so `Pacifist` and `NoGrenades` set by the
     scripts change how they fight.
   - `Ai.DefaultGoal` takes only an `idle` goal (kind 0x11). Its
     priority is `Priority` (a number, or `loPri` 0.25, `medPri` 3,
     `hiPri` 14; 0x8230CC50), 4.5 when absent, times 0.9. It replaces
     the mind's default goal (+0x720). The port keeps it per person.
     No shipped script calls `MrxAi.DefaultGoal` (0 sites), so in play
     nothing sets one; `m2-alpha` has no use for it yet.
   - `Human.Scrub(character)` queues for removal (0x8357F9B8) every
     `Sticky` object (store 0x83655460) linked to the character (link
     table 0x83656008), except what it holds. `MrxBriefing` calls it
     before a cinematic. The port keeps the person. Its charges stick
     to the world, not to bodies, so nothing is linked to remove yet:
     a charge stuck to a body (0x8228B160 links it to the hit part
     unless the body is kind 1 or 12) is Weapons work.
   - `Pg.ResetSingletonDone()` sets the flow flags 0x83133EE8/9. The
     flow's update (0x82210480) leaves play from its playing state (4)
     when the first is set. `vz` calls it when quitting to the front
     end. `m2-alpha` leaves play for the front end when it is set, as
     the pause menu's Quit does.

   - `Graphics.GetShadowBaseDistance()` (0x823180A0) reads the
     renderer's shadow base distance (+0x2BC0), which
     `SetShadowBaseDistance` writes and the renderer sets to 10 when it
     starts (0x8256D1B0). `MrxBriefing` keeps it, sets 2 for a
     cinematic and puts it back. The port answers the last value set,
     else 10.
   - `Graphics.Monochrome.SetGradient` (0x8231A1E0) sets the monochrome
     pass's gradient (0x821F6D60). Its only caller is the same non-`vz`
     default light, so it keeps nothing.

   Every native called in single-player play is ported. The 18 stubs
   left are the 9 online natives (point 2, on purpose), the front end's
   5 (point 4, the UI thread) and the 4 radar animations `hud.rs`
   serves one level up (point 3).

## Front end and radar

Traced unless marked. Who calls each native is from the scripts.

| Native | Address | Caller | What it does | Port |
|---|---|---|---|---|
| `_GuiInternal.MinimapAnimateObjectiveSize`, `...Alpha`, `...Sonar`, `MinimapUnanimateObjective` | 0x82321168, 0x823213F0, 0x82321638, 0x823219D8 | `MrxGuiBase`'s minimap widget | A blip's animators (see `radar_anim.rs`) | served by `Hud.Radar` in `hud.rs` |
| `Gui.OnShellLoaded()` | 0x8231C598 | `MrxGuiShell`, once the shell's Flash movie has loaded | The first time: queues shell event 8 (an 8-slot queue at 0x82F145B0). After that, when a profile step is pending (0x83134404 non-zero): sets it to 4 and runs the sign-in and profile step 0x8237B1F8 (sign-in prompt, the profile load `loadpreopnomu`, `disableSave`). Xbox sign-in; Inferred: nothing on the PC needs it | none |
| `Gui.FindGuiLocation(owner, guid)` | 0x8231ABA8 | `MrxGuiSatellite`, `MrxGuiTutorial` | The object's place on screen in 640 by 480 units, or nothing when it is off the owner's view. The place is the object's position, raised 1 m for one kind of object (component 0xAD431BF0), else the middle of its bounding box. The view is the second player's when the owner's player slot is the second | none |
| `Sys.GetShellCode()` | 0x82346310 | `MrxGuiShell` (build number box) | A hex code made from a checksum (0x82446968, seed 0x15F119BE, 0x12D bytes) folded to 16 bits, a profile byte (+0xCD) and a flag (0x82B7C952). The shell spaces its first characters out and shows them; with no answer it shows "3 9 2 1 4 0" | none; answering nothing gives the shell's own default |
| `Sys.StartSingleplayer(level, script)` | 0x82344850 | `MrxGuiShell` new game | Starts a single-player game (0x8220D848): online, sends the two names as net message 8; else pushes the start state (0x822119E8) and posts event 0x20BC86EA | `m2-alpha` `shell.rs` stands in |
| `Pg.AchievementIsGranted(name, index, count)` | 0x82338E50 | `MrxAchievements` | True when `name` is given, `index` is 0 to 49 and the profile's counter `index` (+0x348C, the one `AchievementAddCount` raises) is at least `count` | ported (`ported_sys.rs`) |
| `Player.SetAvailableCostumes(n)` | 0x8233FD00 | not found in the listings (the costume logic in `WifPmcInterior` keeps its own count and reads `Player.GetAvailableCostumes` only on a client) | Writes `n`'s low byte to the profile's byte +0x222 (options +0x1B2), which `GetAvailableCostumes` reads | ported (`ported_sys.rs`) |

## Port checklist

1. Done: `Graphics.Atmosphere`'s block (2026-12-11).
2. The four radar objective animations need nothing: the port serves
   them through `Hud.Radar` (`radar_anim.rs`).
3. Done for the one-offs (2026-12-11). Front end: the UI thread (see
   [Front end and radar](#front-end-and-radar)).
4. Check the `ObjectFilter` stubs against method calls before you call
   them unused.
5. Update `examples/natives.rs` to the 30 libraries above.
6. Leave the `Net` lobby natives for co-op.

## Answers for other pages

- **Skirmishes** ([factions.md](factions.md)): no shipped script calls
  `Pg.AddSkirmishTemplate`, `Pg.SetSkirmishTable` or
  `Pg.SetGlobalSkirmishState`. Inferred: the engine's skirmish system is
  not used in shipped play.
- **Pursuit restrictions and tweaks** ([factions.md](factions.md)): no
  call sites for `RestrictAllPursuit`, `RestrictPursuitFaction`,
  `RestrictPursuitType`, `ClearPursuitRestrictions`, `AdjustPursuitLevel`,
  `AdjustPursuitTimer`, `SetMaxPursuitLevel`, `SetMaxPursuitTime` or
  `TweakPursuitParam`.
- **Retry position** ([death.md](death.md)): `Player.GetRetryPosition` is
  not in the port, and no shipped script calls it.

## Not called by the shipped scripts

These 184 natives are stubs or missing, but no shipped script calls them
(as far as the limits above allow). They matter only for mods.

- `Sys` (7): AddStringDb, Callback, ClearStringDb, Date, FlushAssets, MemUsage, Time.
- `Pg` (26): AddSkirmishTemplate, AdjustPursuitLevel, AdjustPursuitTimer, ClearPursuitRestrictions, EnableRoad, FastCollectBoats, FastCollectCars, FastCollectJets, FastCollectProps, FastCollectUsables, GetAllGuidsByName, GetTetherDiameterEnd, GetWarningRadius, ReloadAsset, RestrictAllPursuit, RestrictPursuitFaction, RestrictPursuitType, SetGlobalSkirmishState, SetMaxPursuitLevel, SetMaxPursuitTime, SetSkirmishTable, SetWarningRadius, SpawnPlayer, SpawnPlayerAdvanced, SpawnRelative, TweakPursuitParam.
- `Object` (17): ApplyAngularImpulse, AreEqual, BeginQueuedAcceleration, GetHardpointPitch, GetHardpointYaw, GetHeightAboveTerrain, GetInvincible, GetModelName, GetVelocitySquared, GetVelocityVector, QueueAcceleration, RemoveFromDisposer, RevertHibernationDistance, SetMass, SetPositionToObject, StopAnimation, TransformLocalToWorld.
- `Player` (25): AddSatelliteScanTarget, CheckSpawnPos, ClaimSeat, GetAllBoundaryGuid, GetCurrentLocalPlayers, GetLocalId, GetMaximumLocalPlayers, GetName, GetOutBoundary, GetProfileCharacter, GetProfileUpgrade, GetRetryPosition, GetSeat, GetViewport, IsInWarningZone, IsJoined, SetPlayerStart, SetProfileCharacter, SetProfileUpgrade, SetSatelliteScanCallbacks, SetSatelliteScanPaused, SetSurvivalModeCallback, SetSwimmingSearchRadius, SetupSatelliteScan, UnClaimSeat.
- `Ai` (22): Admire, ChangeRelation, ClearSpawnListChanges, EveryoneOut, GetAttrib, GetPerceivability, GetSpawnList, GetSpawnListChangeInfo, GetSubjectData, GoIn, HeliDropZoneInfo, HeliLand, HeliTakeoff, RemoveAllSubjects, ResetAllSpawnLists, Rest, SetAttitude, SetDriveThroughMassRatio, SetFacing, SetPerceivability, SetSpawnList, ThreatPerception.
- `Human` (3): Emote, EquipWeapon, StowWeapon.
- `Human.Inventory` (2): DestroyAllWeapons, GetVehicleWeapon.
- `Airstrike` (2): FindExitPoint, SpawnPlaneNew.
- `Gui` (11): EnableFactionMarkers, EnablePickupMarkers, GetLanguageNum, OutputToPIX, SetFactionMarkerSize, SetFactionMarkerVisibleDistance, _MarkerSetBlipLimit, _MarkerSetColor, _MarkerSetFollowGuid, _MarkerSetLocation, _MarkerSetScale.
- `_GuiInternal` (2): GetTextWrapping, SetMinimapRadius.
- `Graphics` (6): GetScreenRatio, ReloadShaders, ScreenShot, SetNumFrameSync, SetScreenRatio, ShowTinyGeometryObject.
- `Graphics.Atmosphere` (18): Change, GetColorValue, GetCurrentSetting, GetIntValue, GetLineRegion, GetLineRegionSetting, Restore, SetAtmosphere, SetHaze, SetIntValue, SetLightAngle, SetLightModifier, SetParticlesPerSecond, SetRainDensity, SetRainSpeed, SetRimColor, SetTurbinity, SetWindDirection.
- `Graphics.Bloom` (4): SetAdaptiveLuminancePercent, SetAdaptiveLuminanceScale, SetAmount, SetTargetLuminance.
- `Graphics.Camera` (1): SetLodParams.
- `Graphics.FuelTrail` (1): Put.
- `Graphics.Grainy` (1): SetGrainOpacity.
- `Graphics.MotionBlur` (1): SetVelocityMultiplier.
- `ObjectFilter` (7): ClearAssociation, ClearFilter, ClearObjects, ClearRelation, SetAssociation, SetRelation, _GC.
- `Net` (6): DialogBoxMustBeSignInToLive, DialogBoxPlayLocal, DialogBoxPlayOffline, KickPlayer, ResetServerList, ShouldPlayOnline.
- `Camera` (3): GetFOV, GetPitch, SetFOV.
- `Junk` (5): CreateRegion, GetModelBBoxExtents, SpawnHomingProjectile, SpawnWithModel, Subdue.
- `ObjectState` (2): SendMessage, SetState.
- `Movie` (4): Pause, Resume, Start, Stop.
- `Animation` (2): GetTranslationForStanceAndAction, PlayFaceAnim.
- `Weapon` (6): GetClipAmmo, GetMaxClipAmmo, IsDesignator, IsPrimary, Reload, SetClipAmmo.

## Every native

Calls are "call sites / scripts". Libraries are in registration order.

### _SYS

| Native | Address | Status | Calls |
|---|---|---|---|
| `_DYNAMIC_IMPORT` | 0x82316628 | alias | loader |
| `_DYNAMIC_REMOVE` | 0x82316830 | alias | loader |
| `_GETFENV` | 0x82316368 | alias | loader |
| `_IMPORT` | 0x82316490 | alias | loader |
| `_INHERIT` | 0x82316528 | alias | loader |
| `_MODULEINDEX` | 0x82316918 | alias | loader |

### Sys

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddStringDb` | 0x82345CE0 | **stub** | 0 |
| `AutoLoad` | 0x82344F70 | impl | 2 / 2 |
| `Callback` | 0x82344F08 | **stub** | 0 |
| `ClearStringDb` | 0x82345D48 | **stub** | 0 |
| `Clock` | 0x823454B0 | impl | 0 |
| `Date` | 0x82345598 | **stub** | 0 |
| `DiffTime` | 0x82345A48 | impl | 0 |
| `DisableAssetPreload` | 0x823451D8 | impl | 0 |
| `FinishedShell` | 0x82344FA0 | impl | 1 / 1 |
| `FlushAssets` | 0x82345208 | **stub** | 0 |
| `ForceNextAutosave` | 0x82346250 | impl | 1 / 1 |
| `GetAssetRequestMax` | 0x82344ED0 | impl | 2 / 1 |
| `GetCharacterTemplate` | 0x82344CF8 | impl | 1 / 1 |
| `GetINIBriefing` | 0x823450A8 | impl | 3 / 2 |
| `GetINILoadLastSave` | 0x82345150 | impl | 0 |
| `GetLanguage` | 0x82345FC8 | impl | 1 / 1 |
| `GetLevelName` | 0x82344B28 | impl | 7 / 5 |
| `GetMasterScriptName` | 0x82344BA0 | impl | 5 / 3 |
| `GetPlatform` | 0x82345F38 | impl | 1 / 1 |
| `GetShellCode` | 0x82346310 | **stub** | 1 / 1 |
| `GetSkipMission` | 0x82344FD0 | impl | 1 / 1 |
| `GetVersion` | 0x82346268 | impl | 1 / 1 |
| `GuidToString` | 0x82344660 | impl | 24 / 10 |
| `HaveActiveProfile` | 0x82346128 | impl | 1 / 1 |
| `IsAutosaveEnabled` | 0x823461B8 | impl | 0 |
| `IsConfirmOnCircle` | 0x82345EF8 | impl | 5 / 4 |
| `IsDemoMode` | 0x823451A8 | impl | 1 / 1 |
| `IsFinalConfig` | 0x82346190 | impl | 1 / 1 |
| `IsGermanSKU` | 0x82345F68 | impl | 3 / 1 |
| `IsLoadingOrStreaming` | 0x823448D8 | impl | 1 / 1 |
| `MainTime` | 0x82345250 | impl | 1 / 1 |
| `MainTimeStamp` | 0x82345330 | impl | 4 / 3 |
| `MemUsage` | 0x82344488 | **stub** | 0 |
| `NoHud` | 0x82345180 | impl | 1 / 1 |
| `PlayIntroMovies` | 0x82345AC8 | impl | 1 / 1 |
| `RealTime` | 0x823452C0 | impl | 0 |
| `RealTimeStamp` | 0x82345378 | impl | 1 / 1 |
| `RequestAutosave` | 0x82345D70 | impl | 1 / 1 |
| `RequestGameState` | 0x82344710 | impl | 28 / 13 |
| `RequiredAsset` | 0x82344D70 | impl | 2 / 1 |
| `RumbleEnabled` | 0x82345B58 | impl | 1 / 1 |
| `SetAssetRequestMax` | 0x82344E60 | impl | 2 / 1 |
| `SetAutosaveEnabled` | 0x823461E8 | impl | 0 |
| `SetINIBriefing` | 0x823450D8 | impl | 2 / 2 |
| `SetLevelName` | 0x82344C18 | impl | 1 / 1 |
| `SetLuaSaveVersion` | 0x82345C80 | impl | 1 / 1 |
| `SetMasterScriptName` | 0x82344C88 | impl | 1 / 1 |
| `SetNumberOfViewports` | 0x823449A0 | impl | 1 / 1 |
| `SetSkipMission` | 0x82345000 | impl | 5 / 2 |
| `SetTimeScale` | 0x82344A40 | impl | 1 / 1 |
| `SetTutorialsEnabled` | 0x82345BB8 | impl | 1 / 1 |
| `StartSingleplayer` | 0x82344850 | **stub** | 1 / 1 |
| `StartWithResources` | 0x82345AF8 | impl | 1 / 1 |
| `StringToGuid` | 0x82344540 | impl | 22 / 8 |
| `SubtitlesEnabled` | 0x82345B28 | impl | 2 / 2 |
| `Time` | 0x82345818 | **stub** | 0 |
| `TimeStampGetElapsed` | 0x82345438 | impl | 5 / 4 |
| `TimeStampMark` | 0x823453C0 | impl | 3 / 2 |
| `ToStringL` | 0x82344170 | alias | 666 / 120 |
| `TutorialsEnabled` | 0x82345B88 | impl | 6 / 3 |
| `WriteToConsole` | 0x828280B0 | no-op | 0 |
| `YAxisInverted` | 0x82345C50 | impl | 1 / 1 |

### Pg

| Native | Address | Status | Calls |
|---|---|---|---|
| `AchievementAddCount` | 0x82338F58 | impl | 2 / 1 |
| `AchievementIsGranted` | 0x82338E50 | impl | 1 / 1 |
| `AddContextAction` | 0x823381E8 | impl | 20 / 13 |
| `AddSkirmishTemplate` | 0x8233AF50 | **stub** | 0 |
| `AdjustPursuitLevel` | 0x82339498 | **stub** | 0 |
| `AdjustPursuitTimer` | 0x82339668 | **stub** | 0 |
| `AssetExists` | 0x82336320 | impl | 1 / 1 |
| `ClearCustomPursuit` | 0x8233A990 | impl | 1 / 1 |
| `ClearPursuitLock` | 0x82339230 | impl | 1 / 1 |
| `ClearPursuitRestrictions` | 0x82339AE0 | **stub** | 0 |
| `ContractActivated` | 0x82338888 | impl | 1 / 1 |
| `ContractCancelled` | 0x82338998 | impl | 1 / 1 |
| `ContractCompleted` | 0x82338938 | impl | 1 / 1 |
| `EnableIntersection` | 0x82338740 | impl | 2 / 1 |
| `EnableRoad` | 0x82338668 | **stub** | 0 |
| `FastCollectBoats` | 0x82335310 | **stub** | 0 |
| `FastCollectBuildings` | 0x823355B0 | impl | 4 / 2 |
| `FastCollectCars` | 0x82334EE8 | **stub** | 0 |
| `FastCollectFlying` | 0x82334CC0 | impl | 1 / 1 |
| `FastCollectGroundVehicles` | 0x82334FE8 | impl | 4 / 4 |
| `FastCollectGroundVehiclesExceptTanks` | 0x82335110 | impl | 0 |
| `FastCollectHelicopters` | 0x82334AC0 | impl | 1 / 1 |
| `FastCollectHumans` | 0x82335210 | impl | 9 / 8 |
| `FastCollectJets` | 0x82334BC0 | **stub** | 0 |
| `FastCollectProps` | 0x82335410 | **stub** | 0 |
| `FastCollectTanks` | 0x82334DE8 | impl | 1 / 1 |
| `FastCollectUsables` | 0x82335510 | **stub** | 0 |
| `FindPointFromCamera` | 0x823374C0 | impl | 46 / 29 |
| `GetAllGuidsByName` | 0x82334448 | **stub** | 0 |
| `GetAllLandingZones` | 0x82334530 | impl | 2 / 1 |
| `GetAwakeObjects` | 0x823356B0 | impl | 1 / 1 |
| `GetBoundaryRadius` | 0x82338478 | impl | 0 |
| `GetDistantSpawnPointOnPath` | 0x82338A28 | impl | 3 / 2 |
| `GetGuidByName` | 0x82334398 | impl | 1146 / 118 |
| `GetLineRegionPoints` | 0x82337CE0 | impl | 2 / 2 |
| `GetLoadingStaticLayers` | 0x828280B0 | no-op | 1 / 1 |
| `GetObjectsInArea` | 0x82335908 | impl | 16 / 6 |
| `GetPursuitState` | 0x82339808 | impl | 1 / 1 |
| `GetTetherDiameterEnd` | 0x82338608 | **stub** | 0 |
| `GetTetherDiameterStart` | 0x823385A8 | impl | 2 / 1 |
| `GetUnloadingStaticLayers` | 0x82335B28 | impl | 2 / 2 |
| `GetWarningRadius` | 0x82338548 | **stub** | 0 |
| `IsPointInBoundary` | 0x82337828 | impl | 2 / 2 |
| `IsStaticLayer` | 0x82335BA0 | impl | 3 / 1 |
| `LoadAsset` | 0x823363D0 | impl | 280 / 35 |
| `LoadGame` | 0x82338828 | impl | 1 / 1 |
| `LoadIsRetry` | 0x823389F8 | impl | 6 / 3 |
| `LoadLayer` | 0x82335C60 | impl | 1 / 1 |
| `LoadingStaticLayers` | 0x828280B0 | no-op | 2 / 1 |
| `LockPursuit` | 0x823390C8 | impl | 1 / 1 |
| `ReloadAsset` | 0x82336450 | **stub** | 0 |
| `ReloadLayer` | 0x82335FC8 | impl | 1 / 1 |
| `RemoveContextAction` | 0x82338398 | impl | 26 / 14 |
| `ResetSingletonDone` | 0x82335B80 | impl | 1 / 1 |
| `RestrictAllPursuit` | 0x82339B88 | **stub** | 0 |
| `RestrictPursuitFaction` | 0x82339BF8 | **stub** | 0 |
| `RestrictPursuitType` | 0x82339D18 | **stub** | 0 |
| `Rumble` | 0x82338D70 | impl | 11 / 4 |
| `SaveGame` | 0x823387C8 | impl | 3 / 3 |
| `SetBoundaryRadius` | 0x82338408 | impl | 1 / 1 |
| `SetCustomPursuit` | 0x8233A858 | impl | 1 / 1 |
| `SetGlobalSkirmishState` | 0x8233B128 | **stub** | 0 |
| `SetMaxPursuitLevel` | 0x82339F28 | **stub** | 0 |
| `SetMaxPursuitTime` | 0x82339FE0 | **stub** | 0 |
| `SetPursuit` | 0x823392B8 | impl | 1 / 1 |
| `SetPursuitLevelTimes` | 0x8233A078 | impl | 1 / 1 |
| `SetPursuitSeconds` | 0x823393B0 | impl | 1 / 1 |
| `SetSkirmishTable` | 0x8233A9B8 | **stub** | 0 |
| `SetWarningRadius` | 0x823384D8 | **stub** | 0 |
| `Spawn` | 0x82336B70 | impl | 110 / 51 |
| `SpawnFromCamera` | 0x82336E58 | impl | 6 / 5 |
| `SpawnPlayer` | 0x823373F0 | **stub** | 0 |
| `SpawnPlayerAdvanced` | 0x82337448 | **stub** | 0 |
| `SpawnRelative` | 0x82336790 | **stub** | 0 |
| `StartHeliWaveSpawner` | 0x8233B6C0 | impl | 1 / 1 |
| `StopHeliWaveSpawner` | 0x8233B990 | impl | 1 / 1 |
| `TweakPursuitParam` | 0x82339E30 | **stub** | 0 |
| `UnloadAsset` | 0x82336410 | impl | 276 / 33 |
| `UnloadLayer` | 0x82335DF8 | impl | 1 / 1 |
| `UnloadingStaticLayers` | 0x82335AD0 | impl | 2 / 1 |

### Object

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddLabel` | 0x82330700 | impl | 7 / 7 |
| `AddQualityRef` | 0x82333050 | impl | 1 / 1 |
| `AddToDisposer` | 0x82333D28 | impl | 4 / 3 |
| `ApplyAngularImpulse` | 0x823318A0 | **stub** | 0 |
| `ApplyImpulse` | 0x82331638 | impl | 6 / 2 |
| `ApplyPointImpulse` | 0x82331748 | impl | 2 / 2 |
| `AreEqual` | 0x82330298 | **stub** | 0 |
| `Attach` | 0x82332750 | impl | 18 / 12 |
| `AttachCargoToWinch` | 0x82333460 | impl | 4 / 4 |
| `BeginQueuedAcceleration` | 0x82333BE8 | **stub** | 0 |
| `CloseGate` | 0x82332F18 | impl | 12 / 6 |
| `Detach` | 0x823328B8 | impl | 17 / 10 |
| `DetachCargoFromWinch` | 0x82333640 | impl | 6 / 3 |
| `DisablePhysics` | 0x82331E28 | impl | 23 / 13 |
| `EnablePhysics` | 0x82331E20 | impl | 8 / 5 |
| `FadeOut` | 0x8232FDB0 | impl | 13 / 8 |
| `GetAttachedObjects` | 0x82332A70 | impl | 1 / 1 |
| `GetCashValue` | 0x8232EAA8 | impl | 1 / 1 |
| `GetDistanceFrom` | 0x8232F688 | impl | 9 / 4 |
| `GetHardpointPitch` | 0x82331578 | **stub** | 0 |
| `GetHardpointPosition` | 0x82331428 | impl | 17 / 9 |
| `GetHardpointYaw` | 0x823314C0 | **stub** | 0 |
| `GetHealth` | 0x8232E540 | impl | 39 / 24 |
| `GetHeightAboveTerrain` | 0x82333C70 | **stub** | 0 |
| `GetHibernationDistance` | 0x82330DE0 | impl | 4 / 4 |
| `GetInvincible` | 0x823303A8 | **stub** | 0 |
| `GetLocalizedName` | 0x8232E990 | impl | 24 / 13 |
| `GetMass` | 0x82330A90 | impl | 2 / 2 |
| `GetMaxHealth` | 0x8232E7B0 | impl | 8 / 8 |
| `GetModelName` | 0x8232F0C0 | **stub** | 0 |
| `GetName` | 0x8232EF88 | impl | 11 / 8 |
| `GetNodeHealth` | 0x8232E898 | impl | 1 / 1 |
| `GetParent` | 0x8232E458 | impl | 8 / 3 |
| `GetPhysicsType` | 0x82331E30 | impl | 3 / 2 |
| `GetPosition` | 0x8232EB58 | impl | 199 / 90 |
| `GetVelocity` | 0x8232ED50 | impl | 4 / 4 |
| `GetVelocitySquared` | 0x8232EC60 | **stub** | 0 |
| `GetVelocityVector` | 0x8232EE40 | **stub** | 0 |
| `GetWinchState` | 0x823336E8 | impl | 0 |
| `GetYaw` | 0x8232EBD8 | impl | 38 / 22 |
| `HasLabel` | 0x823308F8 | impl | 98 / 38 |
| `HasWinch` | 0x823331E0 | impl | 0 |
| `InSeat` | 0x8232FB88 | impl | 5 / 5 |
| `InVehicle` | 0x8232FBF8 | impl | 2 / 2 |
| `InsideBoundary` | 0x823311E0 | impl | 8 / 6 |
| `IsAlive` | 0x8232FA30 | impl | 121 / 47 |
| `IsAttached` | 0x82332980 | impl | 1 / 1 |
| `IsAwake` | 0x82330C90 | impl | 11 / 7 |
| `IsDisguised` | 0x823309B0 | impl | 1 / 1 |
| `IsHibernated` | 0x82330BE8 | impl | 2 / 2 |
| `IsPlayerControlled` | 0x8232FFC8 | impl | 86 / 49 |
| `IsTemplate` | 0x8232E4D8 | impl | 1 / 1 |
| `IsValid` | 0x8232FF50 | impl | 2 / 2 |
| `IsVisible` | 0x82331C10 | impl | 11 / 5 |
| `IsWinched` | 0x82333330 | impl | 7 / 6 |
| `IsWinching` | 0x82333290 | impl | 0 |
| `Kill` | 0x8232FEC8 | impl | 27 / 14 |
| `OpenGate` | 0x82332DD8 | impl | 8 / 7 |
| `OutsideBoundary` | 0x823312B0 | impl | 1 / 1 |
| `PlayAnimation` | 0x82332370 | impl | 3 / 2 |
| `PlayMaterialAnimation` | 0x82332B70 | impl | 11 / 9 |
| `QueueAcceleration` | 0x82333900 | **stub** | 0 |
| `Remove` | 0x8232FCA8 | impl | 86 / 53 |
| `RemoveFromDisposer` | 0x82333DF8 | **stub** | 0 |
| `RemoveLabel` | 0x823307F8 | impl | 4 / 2 |
| `RemoveQualityRef` | 0x82333170 | impl | 1 / 1 |
| `RevertHibernationDistance` | 0x82330FA0 | **stub** | 0 |
| `Revive` | 0x823300F8 | impl | 7 / 4 |
| `SetHealth` | 0x8232E6A8 | impl | 7 / 5 |
| `SetHibernationDistance` | 0x82330EA0 | impl | 2 / 2 |
| `SetInfiniteAmmo` | 0x823305F0 | impl | 21 / 5 |
| `SetInvincible` | 0x82330450 | impl | 23 / 9 |
| `SetMass` | 0x82330B10 | **stub** | 0 |
| `SetModelName` | 0x8232F140 | impl | 1 / 1 |
| `SetName` | 0x8232F000 | impl | 6 / 3 |
| `SetPosition` | 0x8232F2D8 | impl | 21 / 12 |
| `SetPositionToObject` | 0x8232F390 | **stub** | 0 |
| `SetTransformToObject` | 0x8232F510 | impl | 23 / 11 |
| `SetUnkillable` | 0x82330520 | impl | 3 / 3 |
| `SetVisible` | 0x823319B0 | impl | 5 / 3 |
| `SetWinchState` | 0x823337E8 | impl | 4 / 4 |
| `SetYaw` | 0x8232F8B0 | impl | 17 / 13 |
| `StopAllAnimation` | 0x823326D8 | impl | 1 / 1 |
| `StopAnimation` | 0x82332580 | **stub** | 0 |
| `StopAnimationChannel` | 0x82332628 | impl | 1 / 1 |
| `StopMaterialAnimation` | 0x82332D08 | impl | 3 / 3 |
| `TransformLocalToWorld` | 0x82331388 | **stub** | 0 |

### Player

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddBoundary` | 0x8233D400 | impl | 2 / 1 |
| `AddCash` | 0x8233F668 | impl | 1 / 1 |
| `AddFuel` | 0x8233F828 | impl | 1 / 1 |
| `AddSatelliteScanTarget` | 0x8233CB00 | **stub** | 0 |
| `AttachToCharacter` | 0x8233EB10 | impl | 2 / 1 |
| `BindToLocal` | 0x8233EC48 | impl | 1 / 1 |
| `BindToRemote` | 0x8233ED48 | impl | 1 / 1 |
| `CheckSpawnPos` | 0x8233C4A0 | **stub** | 0 |
| `ClaimSeat` | 0x8233F060 | **stub** | 0 |
| `ClearGPS` | 0x8233FF98 | impl | 3 / 2 |
| `ClearPlayerDB` | 0x8233EA20 | impl | 1 / 1 |
| `CreatePlayer` | 0x8233E988 | impl | 1 / 1 |
| `DestroyPlayer` | 0x8233EA90 | impl | 1 / 1 |
| `DetachFromCharacter` | 0x8233EB88 | impl | 2 / 1 |
| `GetAllBoundaryGuid` | 0x8233D690 | **stub** | 0 |
| `GetAllCharacters` | 0x8233E928 | impl | 26 / 20 |
| `GetAllPlayers` | 0x8233E330 | impl | 61 / 31 |
| `GetAllTargetMarkerPos` | 0x8233F470 | impl | 2 / 1 |
| `GetAnyCharacter` | 0x8233E8C8 | impl | 201 / 64 |
| `GetAvailableCostumes` | 0x8233FCC8 | impl | 1 / 1 |
| `GetCamera` | 0x8233BF58 | impl | 18 / 12 |
| `GetCameraXZHeading` | 0x8233BC58 | impl | 3 / 2 |
| `GetCash` | 0x8233F588 | impl | 6 / 2 |
| `GetCharacter` | 0x8233BA68 | impl | 66 / 36 |
| `GetControlBindingType` | 0x8233DC90 | impl | 1 / 1 |
| `GetControlledObject` | 0x8233BBA0 | impl | 12 / 7 |
| `GetCurrentLocalPlayers` | 0x8233E6A8 | **stub** | 0 |
| `GetCurrentPlayers` | 0x8233E290 | impl | 16 / 10 |
| `GetFuel` | 0x8233F728 | impl | 6 / 3 |
| `GetFuelCapacity` | 0x8233F8D0 | impl | 5 / 2 |
| `GetLocalCharacter` | 0x8233E830 | impl | 146 / 66 |
| `GetLocalId` | 0x8233E6D8 | **stub** | 0 |
| `GetLocalPlayer` | 0x8233E748 | impl | 86 / 29 |
| `GetLocalPlayerId` | 0x8233E7C0 | impl | 2 / 1 |
| `GetMaximumLocalPlayers` | 0x8233E678 | **stub** | 0 |
| `GetMaximumPlayers` | 0x8233E258 | impl | 2 / 1 |
| `GetName` | 0x8233B9C0 | **stub** | 0 |
| `GetOutBoundary` | 0x8233D280 | **stub** | 0 |
| `GetPlayer` | 0x8233E2C0 | impl | 7 / 2 |
| `GetPlayerId` | 0x8233E408 | impl | 3 / 1 |
| `GetPlayerStart` | 0x8233EF90 | impl | 2 / 2 |
| `GetPrimaryCharacter` | 0x8233E1A8 | impl | 65 / 28 |
| `GetPrimaryPlayer` | 0x8233E118 | impl | 37 / 16 |
| `GetProfileCharacter` | 0x8233F978 | **stub** | 0 |
| `GetProfileCostume` | 0x8233FAE8 | impl | 2 / 2 |
| `GetProfileUpgrade` | 0x8233FA20 | **stub** | 0 |
| `GetRetryPosition` | 0x8233F3D8 | **stub** | 0 |
| `GetSeat` | 0x8233BB00 | **stub** | 0 |
| `GetSecondaryCharacter` | 0x8233E200 | impl | 118 / 28 |
| `GetSecondaryPlayer` | 0x8233E160 | impl | 24 / 12 |
| `GetTargetUnderReticle` | 0x8233DF68 | impl | 4 / 2 |
| `GetVehicleDisguise` | 0x823401A0 | impl | 6 / 2 |
| `GetVehicleDisguiseState` | 0x82340438 | impl | 2 / 2 |
| `GetViewport` | 0x8233BD40 | **stub** | 0 |
| `GetViewportId` | 0x8233BE88 | impl | 2 / 1 |
| `InCinematicMode` | 0x8233CE08 | impl | 1 / 1 |
| `IsBoundaryDeath` | 0x8233D9A0 | impl | 3 / 2 |
| `IsCoopMultiplayer` | 0x8233E058 | impl | 5 / 5 |
| `IsInWarningZone` | 0x8233D330 | **stub** | 0 |
| `IsJoined` | 0x8233E4A8 | **stub** | 0 |
| `IsLocal` | 0x8233E528 | impl | 43 / 33 |
| `IsPositionOutBoundary` | 0x8233D860 | impl | 1 / 1 |
| `IsRemote` | 0x8233E610 | impl | 5 / 3 |
| `RemoveAllBoundary` | 0x8233D5D8 | impl | 1 / 1 |
| `RemoveBoundary` | 0x8233D500 | impl | 1 / 1 |
| `RemovePlayerJoinedCallback` | 0x8233EF00 | impl | 1 / 1 |
| `RemovePlayerLeftCallback` | 0x8233EF48 | impl | 1 / 1 |
| `RequestPDAMapModeCancel` | 0x8233C3E8 | impl | 1 / 1 |
| `RequestPDAMapModeExit` | 0x8233C310 | impl | 1 / 1 |
| `SetAimMode` | 0x8233FEE0 | impl | 17 / 3 |
| `SetAvailableCostumes` | 0x8233FD00 | implemented | 1 / 1 |
| `SetBoundaryCallback` | 0x8233D798 | impl | 1 / 1 |
| `SetCash` | 0x8233F5C0 | impl | 5 / 2 |
| `SetCinematicMode` | 0x8233CCC0 | impl | 6 / 4 |
| `SetFuel` | 0x8233F760 | impl | 6 / 3 |
| `SetFuelCapacity` | 0x8233F908 | impl | 1 / 1 |
| `SetGrappleEnabled` | 0x8233FD70 | impl | 1 / 1 |
| `SetHealthClamp` | 0x8233D110 | impl | 2 / 1 |
| `SetInPmc` | 0x8233FE28 | impl | 2 / 1 |
| `SetInputEnabled` | 0x8233CF68 | impl | 5 / 2 |
| `SetOutBoundary` | 0x8233CEB0 | impl | 4 / 2 |
| `SetOutfit` | 0x8233FB90 | impl | 2 / 1 |
| `SetPDAMapMode` | 0x8233C550 | impl | 3 / 1 |
| `SetPDAMapModeCallback` | 0x8233C138 | impl | 5 / 2 |
| `SetPDAMapModeCancelCallback` | 0x8233C240 | impl | 1 / 1 |
| `SetPlayerJoinedCallback` | 0x8233EE30 | impl | 1 / 1 |
| `SetPlayerLeftCallback` | 0x8233EE98 | impl | 1 / 1 |
| `SetPlayerStart` | 0x8233EFF0 | **stub** | 0 |
| `SetProfileCharacter` | 0x8233F9B0 | **stub** | 0 |
| `SetProfileCostume` | 0x8233FB20 | impl | 1 / 1 |
| `SetProfileUpgrade` | 0x8233FA58 | **stub** | 0 |
| `SetSatelliteScanCallbacks` | 0x8233C9D8 | **stub** | 0 |
| `SetSatelliteScanMode` | 0x8233C730 | impl | 1 / 1 |
| `SetSatelliteScanPaused` | 0x8233CBF0 | **stub** | 0 |
| `SetScopeEnabled` | 0x82340030 | impl | 6 / 3 |
| `SetSeatMovementLocks` | 0x8233DAD8 | impl | 3 / 1 |
| `SetSurvivalMode` | 0x8233D030 | impl | 2 / 1 |
| `SetSurvivalModeCallback` | 0x8233D1C8 | **stub** | 0 |
| `SetSwimmingSearchRadius` | 0x823401F8 | **stub** | 0 |
| `SetVehicleControlsLock` | 0x8233DBD8 | impl | 0 |
| `SetVehicleDisguise` | 0x82340138 | impl | 1 / 1 |
| `SetWaitForInGame` | 0x8233F358 | impl | 3 / 1 |
| `SetupSatelliteScan` | 0x8233C800 | **stub** | 0 |
| `TeleportCamera` | 0x8233C000 | impl | 3 / 1 |
| `UnClaimSeat` | 0x8233F1F8 | **stub** | 0 |
| `Unbind` | 0x8233EDD8 | impl | 1 / 1 |
| `VehicleDisguise` | 0x823402B8 | impl | 2 / 1 |

### Event

| Native | Address | Status | Calls |
|---|---|---|---|
| `Create` | 0x823583C8 | impl | 587 / 152 |
| `CreatePersistent` | 0x823583D0 | impl | 96 / 53 |
| `Delete` | 0x823583D8 | impl | 518 / 105 |
| `Post` | 0x82358470 | impl | 54 / 23 |

### Ai

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddInfraction` | 0x823137C8 | impl | 8 / 4 |
| `AddRoadException` | 0x828280B0 | no-op | 0 |
| `AddSubject` | 0x82312F58 | impl | 1 / 1 |
| `Admire` | 0x82313280 | **stub** | 0 |
| `Anchor` | 0x82310EB8 | impl | 9 / 3 |
| `ChangeRelation` | 0x82313650 | **stub** | 0 |
| `ClearSpawnListChanges` | 0x8230DB58 | **stub** | 0 |
| `DefaultGoal` | 0x82310190 | impl | 1 / 1 |
| `Deliver` | 0x82311C50 | impl | 2 / 2 |
| `Deploy` | 0x82311ED0 | impl | 7 / 6 |
| `Enable` | 0x82311898 | impl | 11 / 5 |
| `EveryoneOut` | 0x82312340 | **stub** | 0 |
| `Feed` | 0x828280B0 | no-op | 0 |
| `GetAttrib` | 0x82311358 | **stub** | 0 |
| `GetFactionGuid` | 0x82313728 | impl | 2 / 2 |
| `GetFeeling` | 0x82313350 | impl | 2 / 2 |
| `GetPerceivability` | 0x82312E70 | **stub** | 0 |
| `GetRelation` | 0x823134E0 | impl | 9 / 9 |
| `GetSpawnList` | 0x8230D5E8 | **stub** | 0 |
| `GetSpawnListChangeInfo` | 0x8230D7A0 | **stub** | 0 |
| `GetState` | 0x82311608 | impl | 1 / 1 |
| `GetSubjectData` | 0x82313130 | **stub** | 0 |
| `GoIn` | 0x82312BD8 | **stub** | 0 |
| `Goal` | 0x8230FFB8 | impl | 120 / 36 |
| `HeliDropZoneInfo` | 0x823127A8 | **stub** | 0 |
| `HeliLand` | 0x82311DB8 | **stub** | 0 |
| `HeliTakeoff` | 0x82312450 | **stub** | 0 |
| `LivingWorld` | 0x82311238 | impl | 1 / 1 |
| `Plan` | 0x828280B0 | no-op | 0 |
| `PlanClear` | 0x828280B0 | no-op | 0 |
| `PlanIterate` | 0x828280B0 | no-op | 0 |
| `PlanSetConditions` | 0x828280B0 | no-op | 0 |
| `PlanSetGoal` | 0x828280B0 | no-op | 0 |
| `RemoveAllSubjects` | 0x823130D0 | **stub** | 0 |
| `RemoveExclusionZone` | 0x828280B0 | no-op | 2 / 2 |
| `RemoveGoal` | 0x82310308 | impl | 16 / 8 |
| `RemoveRoadException` | 0x828280B0 | no-op | 0 |
| `RemoveSubject` | 0x82312FE8 | impl | 1 / 1 |
| `ResetAllSpawnLists` | 0x8230DD28 | **stub** | 0 |
| `Rest` | 0x823132E8 | **stub** | 0 |
| `Role` | 0x82310D50 | impl | 14 / 9 |
| `SetAttitude` | 0x823139D8 | **stub** | 0 |
| `SetDriveThroughMassRatio` | 0x82311A68 | **stub** | 0 |
| `SetExclusionZone` | 0x828280B0 | no-op | 0 |
| `SetFacing` | 0x82311098 | **stub** | 0 |
| `SetFeeling` | 0x82313408 | impl | 1 / 1 |
| `SetHaste` | 0x82311968 | impl | 6 / 5 |
| `SetInfractionMultiplier` | 0x823138B8 | impl | 6 / 3 |
| `SetLaneActive` | 0x828280B0 | no-op | 3 / 2 |
| `SetPerceivability` | 0x82312D40 | **stub** | 0 |
| `SetPriorityTarget` | 0x82311B98 | impl | 2 / 2 |
| `SetRelation` | 0x82313578 | impl | 13 / 6 |
| `SetRoadSpawning` | 0x828280B0 | no-op | 0 |
| `SetSidewalkSpawning` | 0x828280B0 | no-op | 0 |
| `SetSpawnList` | 0x8230D910 | **stub** | 0 |
| `SetState` | 0x823114A0 | impl | 6 / 5 |
| `SetTrafficSpawning` | 0x828280B0 | no-op | 0 |
| `ShowObjectSpawners` | 0x828280B0 | no-op | 0 |
| `Squad` | 0x82310428 | impl | 9 / 2 |
| `Talk` | 0x828280B0 | no-op | 0 |
| `Temp` | 0x828280B0 | no-op | 0 |
| `TestDropZone` | 0x82312540 | impl | 5 / 4 |
| `ThreatPerception` | 0x82311750 | **stub** | 0 |
| `TweakAttachedSpawners` | 0x8230D450 | impl | 31 / 5 |
| `TweakAttachedSpawnersInGroup` | 0x8230D4E0 | impl | 14 / 4 |
| `Water` | 0x828280B0 | no-op | 0 |

### Human

| Native | Address | Status | Calls |
|---|---|---|---|
| `DisableWeapons` | 0x82325490 | impl | 25 / 9 |
| `DoAction` | 0x823247C0 | impl | 6 / 4 |
| `Drop` | 0x82325100 | impl | 3 / 3 |
| `Emote` | 0x82324C58 | **stub** | 0 |
| `EnableWeapons` | 0x82325488 | impl | 2 / 2 |
| `EquipWeapon` | 0x82325590 | **stub** | 0 |
| `ForceExitSeatNoSnap` | 0x82324758 | impl | 8 / 4 |
| `Inventory.DestroyAllWeapons` | 0x823266E0 | **stub** | 0 |
| `Inventory.DropWeapon` | 0x82326548 | impl | 17 / 8 |
| `Inventory.EquipWeapon` | 0x823265D0 | impl | 4 / 1 |
| `Inventory.GetAllWeapons` | 0x82325EA0 | impl | 27 / 10 |
| `Inventory.GetPrimaryWeapon` | 0x82325B18 | impl | 9 / 4 |
| `Inventory.GetSecondaryWeapon` | 0x82325C90 | impl | 2 / 1 |
| `Inventory.GetVehicleWeapon` | 0x82325E08 | **stub** | 0 |
| `Inventory.ReloadAll` | 0x82326740 | impl | 1 / 1 |
| `Inventory.SetAllWeapons` | 0x82326218 | impl | 25 / 8 |
| `IsCarrying` | 0x82325068 | impl | 3 / 3 |
| `IsGrappling` | 0x823251E0 | impl | 2 / 2 |
| `IsSwimming` | 0x82324FB8 | impl | 2 / 1 |
| `Knockdown` | 0x82324D28 | impl | 4 / 2 |
| `PersistTransform` | 0x82324EB8 | impl | 3 / 2 |
| `PlayRawAnimation` | 0x82324C60 | impl | 5 / 2 |
| `Scrub` | 0x823258F8 | impl | 1 / 1 |
| `SetAllowCorpseCleanup` | 0x823257E8 | impl | 3 / 2 |
| `SetFireLock` | 0x82325498 | impl | 4 / 1 |
| `SetJostleEnabled` | 0x82325A50 | impl | 1 / 1 |
| `SetPreemptiveRagdoll` | 0x82324E30 | impl | 4 / 1 |
| `SetState` | 0x82324C68 | impl | 58 / 11 |
| `StopGrappling` | 0x82325258 | impl | 2 / 2 |
| `StowWeapon` | 0x82325708 | **stub** | 0 |

### Debug

| Native | Address | Status | Calls |
|---|---|---|---|
| `Assert` | 0x828280B0 | no-op | 48 / 27 |
| `GetCallstack` | 0x828280B0 | no-op | 7 / 3 |
| `LogError` | 0x828280B0 | no-op | 0 |
| `LogInfo` | 0x828280B0 | no-op | 0 |
| `LogWarning` | 0x828280B0 | no-op | 0 |
| `Printf` | 0x828280B0 | no-op | 1675 / 186 |

### Vehicle

| Native | Address | Status | Calls |
|---|---|---|---|
| `CancelHijack` | 0x823486D8 | impl | 1 / 1 |
| `ClearControls` | 0x82348C70 | impl | 1 / 1 |
| `CloseDoor` | 0x82347F80 | impl | 3 / 2 |
| `EnableTurret` | 0x82347BA0 | impl | 11 / 7 |
| `Enter` | 0x82347558 | impl | 14 / 8 |
| `EnterBySeatGuid` | 0x82347748 | impl | 3 / 2 |
| `Exit` | 0x823478B8 | impl | 21 / 16 |
| `GetDriver` | 0x823467C8 | impl | 112 / 46 |
| `GetFromRider` | 0x82346830 | impl | 26 / 19 |
| `GetFromSeat` | 0x82346830 | impl | 0 |
| `GetRiderFromSeat` | 0x82346938 | impl | 0 |
| `GetRiders` | 0x82346530 | impl | 20 / 15 |
| `GetSeatByType` | 0x823469A8 | impl | 6 / 3 |
| `GetSeatFromRider` | 0x823468C8 | impl | 5 / 2 |
| `GetSeatParams` | 0x82346AF8 | impl | 1 / 1 |
| `GetSeatToSeat` | 0x82346F00 | impl | 1 / 1 |
| `HijackAbort` | 0x823479B0 | impl | 4 / 4 |
| `HijackAbortDone` | 0x82347A18 | impl | 2 / 1 |
| `HijackComplete` | 0x82347AD8 | impl | 4 / 4 |
| `HijackStart` | 0x82348488 | impl | 1 / 1 |
| `IsFlipped` | 0x82348358 | impl | 0 |
| `IsFlying` | 0x82348250 | impl | 4 / 4 |
| `IsHijackBad` | 0x823488F0 | impl | 0 |
| `IsHijackRemote` | 0x823483D8 | impl | 1 / 1 |
| `IsSeatALadder` | 0x82347408 | impl | 1 / 1 |
| `IsSeatBlocked` | 0x82347240 | impl | 1 / 1 |
| `OpenDoor` | 0x82347EE0 | impl | 2 / 2 |
| `RestoreAmmo` | 0x82348A98 | impl | 0 |
| `RestoreHealth` | 0x82348A38 | impl | 0 |
| `SetCanPlayerUse` | 0x82346D10 | impl | 2 / 2 |
| `SetHijackState` | 0x82348578 | impl | 1 / 1 |
| `SetHijackSuccess` | 0x82348628 | impl | 1 / 1 |
| `SetParts` | 0x82348AF8 | impl | 27 / 5 |
| `SetTurretPitch` | 0x82347D20 | impl | 2 / 2 |
| `SetTurretYaw` | 0x82347E00 | impl | 4 / 4 |
| `SpinHeli` | 0x82348150 | impl | 1 / 1 |
| `StartTankHijackMotion` | 0x82348020 | impl | 1 / 1 |
| `StopTankHijackMotion` | 0x823480B8 | impl | 2 / 1 |
| `TransferToSeat` | 0x823474A0 | impl | 1 / 1 |
| `Usable` | 0x823487C0 | impl | 13 / 8 |

### Airstrike

| Native | Address | Status | Calls |
|---|---|---|---|
| `ConeSpawn` | 0x82314FB0 | impl | 12 / 3 |
| `EquipDesignator` | 0x823156E0 | impl | 3 / 3 |
| `FindDesignatorOwner` | 0x82315C60 | impl | 1 / 1 |
| `FindExitPoint` | 0x82315428 | **stub** | 0 |
| `Flyby` | 0x823158D0 | impl | 19 / 19 |
| `RefillDesignator` | 0x82315870 | impl | 2 / 1 |
| `RemoveDesignator` | 0x82315800 | impl | 2 / 1 |
| `SpawnCarpetBombLine` | 0x823150D0 | impl | 2 / 1 |
| `SpawnDirectedObject` | 0x82315AE0 | impl | 3 / 1 |
| `SpawnOrdnance` | 0x82314B20 | impl | 18 / 16 |
| `SpawnPlaneNew` | 0x82315528 | **stub** | 0 |
| `SpawnTargettedOrdnance` | 0x82314D20 | impl | 6 / 6 |

### Gui

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddObjective` | 0x828280B0 | no-op | 0 |
| `DoSigninCheck` | 0x8231C570 | impl | 1 / 1 |
| `EnableFactionMarkers` | 0x8231C008 | **stub** | 0 |
| `EnablePickupMarkers` | 0x8231C2C8 | **stub** | 0 |
| `EnablePlayerMarkers` | 0x8231C470 | impl | 5 / 1 |
| `EnableVehicleEntranceMarkers` | 0x8231C120 | impl | 0 |
| `FindGuiLocation` | 0x8231ABA8 | **stub** | 2 / 2 |
| `GetLanguageName` | 0x8231C508 | impl | 1 / 1 |
| `GetLanguageNum` | 0x8231C4D0 | **stub** | 0 |
| `GetReticlePosition` | 0x8231AAB8 | impl | 5 / 1 |
| `IsPdaOnSelect` | 0x8231AB50 | impl | 1 / 1 |
| `LoadFont` | 0x8231AA58 | impl | 1 / 1 |
| `LoadTexture` | 0x8231A9F8 | impl | 27 / 2 |
| `OnGlobalExit` | 0x8231C648 | impl | 1 / 1 |
| `OnShellLoaded` | 0x8231C598 | **stub** | 1 / 1 |
| `OutputToPIX` | 0x8231C6D8 | **stub** | 0 |
| `SetFactionMarkerSize` | 0x8231C1A8 | **stub** | 0 |
| `SetFactionMarkerVisibleDistance` | 0x8231BF78 | **stub** | 0 |
| `SetPickupMarkerSize` | 0x8231C350 | impl | 2 / 1 |
| `SetPickupMarkerVisibleDistance` | 0x8231C3E0 | impl | 1 / 1 |
| `SetVehicleEntranceMarkerSize` | 0x8231C238 | impl | 0 |
| `SetVehicleEntranceMarkerVisibleDistance` | 0x8231C090 | impl | 0 |
| `ShowLoadingHints` | 0x8231C678 | impl | 2 / 1 |
| `_MarkerAdd` | 0x8231AEE8 | alias | 11 / 9 |
| `_MarkerAdd3D` | 0x8231B5A8 | alias | 3 / 1 |
| `_MarkerAddDisc` | 0x8231B410 | alias | 5 / 4 |
| `_MarkerAddOld` | 0x8231B828 | alias | 1 / 1 |
| `_MarkerAddTripwire` | 0x8231B230 | alias | 1 / 1 |
| `_MarkerHaltPulse` | 0x8231BC90 | alias | 1 / 1 |
| `_MarkerPulse` | 0x8231BB88 | alias | 3 / 2 |
| `_MarkerRemove` | 0x8231BB20 | alias | 26 / 13 |
| `_MarkerSetBlipLimit` | 0x8231B7B0 | **stub** | 0 |
| `_MarkerSetColor` | 0x8231BD80 | **stub** | 0 |
| `_MarkerSetFollowGuid` | 0x8231BE78 | **stub** | 0 |
| `_MarkerSetLocation` | 0x8231BCF8 | **stub** | 0 |
| `_MarkerSetScale` | 0x8231BEF8 | **stub** | 0 |

### _GuiInternal

| Native | Address | Status | Calls |
|---|---|---|---|
| `ActivateWidget` | 0x8231D448 | impl | 2 / 1 |
| `AddPdaMapBlips` | 0x82324430 | impl | 2 / 1 |
| `AddWidgetChild` | 0x8231E000 | impl | 1 / 1 |
| `AnimateSprite` | 0x82323368 | impl | 1 / 1 |
| `AnimateText` | 0x82320250 | impl | 1 / 1 |
| `CallFlashScriptFunction` | 0x823229D8 | impl | 1 / 1 |
| `CorrectWidgetForResolution` | 0x8231E6D8 | impl | 3 / 1 |
| `CreateFlashWidget` | 0x82321E98 | impl | 1 / 1 |
| `CreateImageWidget` | 0x8231E928 | impl | 1 / 1 |
| `CreateMovieWidget` | 0x82323630 | impl | 1 / 1 |
| `CreateSpriteWidget` | 0x82322F30 | impl | 1 / 1 |
| `CreateTextWidget` | 0x8231F5D0 | impl | 1 / 1 |
| `CreateWidget` | 0x8231C898 | impl | 1 / 1 |
| `DeleteWidget` | 0x8231C938 | impl | 1 / 1 |
| `DisableImagePieSliceRender` | 0x8231F520 | impl | 1 / 1 |
| `GetFlashPlaySpeed` | 0x823220F0 | impl | 1 / 1 |
| `GetImageClockElapsed` | 0x8231F2D8 | impl | 1 / 1 |
| `GetImageRotation` | 0x8231EBA0 | impl | 1 / 1 |
| `GetImageTextureCoordinates` | 0x8231EDF0 | impl | 2 / 1 |
| `GetMovieCurrentFrameNumber` | 0x82323A78 | impl | 1 / 1 |
| `GetTextHeight` | 0x8231FB20 | impl | 1 / 1 |
| `GetTextJustification` | 0x8231FCD8 | impl | 1 / 1 |
| `GetTextScale` | 0x8231FEC0 | impl | 1 / 1 |
| `GetTextText` | 0x8231F740 | impl | 1 / 1 |
| `GetTextWidth` | 0x8231FA68 | impl | 1 / 1 |
| `GetTextWrapping` | 0x8231F9C0 | **stub** | 0 |
| `GetWidgetAnchoring` | 0x8231D8F8 | impl | 1 / 1 |
| `GetWidgetChildren` | 0x8231E3E8 | impl | 1 / 1 |
| `GetWidgetColor` | 0x8231D080 | impl | 2 / 1 |
| `GetWidgetCorrectedLocation` | 0x8231CDC8 | impl | 1 / 1 |
| `GetWidgetIgnoresPause` | 0x8231D3A8 | impl | 1 / 1 |
| `GetWidgetLocation` | 0x8231CC48 | impl | 2 / 1 |
| `GetWidgetSleep` | 0x8231D5B0 | impl | 1 / 1 |
| `GetWidgetViewport` | 0x8231DF60 | impl | 1 / 1 |
| `GetWidgetVisible` | 0x8231D238 | impl | 1 / 1 |
| `HaltSpriteAnimation` | 0x82323490 | impl | 1 / 1 |
| `HaltTextAnimation` | 0x82320398 | impl | 1 / 1 |
| `InterpolateWidget` | 0x8231DA18 | impl | 2 / 1 |
| `MinimapAddObjective` | 0x82320DF0 | impl | 2 / 1 |
| `MinimapAnimateObjectiveAlpha` | 0x823213F0 | **stub** | 1 / 1 |
| `MinimapAnimateObjectiveSize` | 0x82321168 | **stub** | 1 / 1 |
| `MinimapAnimateObjectiveSonar` | 0x82321638 | **stub** | 1 / 1 |
| `MinimapCreate` | 0x82320440 | impl | 1 / 1 |
| `MinimapDelete` | 0x82321C60 | impl | 1 / 1 |
| `MinimapRemoveObjective` | 0x82321B68 | impl | 1 / 1 |
| `MinimapSetFocusLocation` | 0x82320870 | impl | 1 / 1 |
| `MinimapSetPlayerLocation` | 0x82320868 | impl | 1 / 1 |
| `MinimapSetRange` | 0x82320A20 | impl | 2 / 1 |
| `MinimapSetRotation` | 0x82320950 | impl | 1 / 1 |
| `MinimapUnanimateObjective` | 0x823219D8 | **stub** | 1 / 1 |
| `MinimapUpdate` | 0x82320670 | impl | 1 / 1 |
| `PauseFlash` | 0x82322198 | impl | 1 / 1 |
| `PauseMovie` | 0x823238B8 | impl | 1 / 1 |
| `PlayFlash` | 0x82322280 | impl | 1 / 1 |
| `PlayMovie` | 0x823237E0 | impl | 1 / 1 |
| `PushWidgetToBack` | 0x8231D6D0 | impl | 1 / 1 |
| `PushWidgetToFront` | 0x8231D660 | impl | 1 / 1 |
| `RegisterForPdaUpdate` | 0x82323CA0 | impl | 2 / 1 |
| `RemoveAllWidgetChildren` | 0x8231E318 | impl | 1 / 1 |
| `RemovePdaBlip` | 0x82324640 | impl | 3 / 1 |
| `RemoveWidgetChild` | 0x8231E238 | impl | 1 / 1 |
| `RestartFlash` | 0x82322350 | impl | 1 / 1 |
| `SendFlashInput` | 0x823223F8 | impl | 3 / 2 |
| `SendFlashLeftAnalogInput` | 0x82322558 | impl | 1 / 1 |
| `SendFlashRightAnalogInput` | 0x82322648 | impl | 1 / 1 |
| `SetFlashCallback` | 0x82322738 | impl | 1 / 1 |
| `SetFlashPauseMenu` | 0x82322D50 | impl | 1 / 1 |
| `SetFlashPlaySpeed` | 0x82322020 | impl | 1 / 1 |
| `SetFlashSwfFile` | 0x82321F38 | impl | 1 / 1 |
| `SetFlashTesselationAllowed` | 0x82322890 | impl | 1 / 1 |
| `SetImageClockAnimation` | 0x8231F0B0 | impl | 1 / 1 |
| `SetImageClockCallback` | 0x8231F1E0 | impl | 1 / 1 |
| `SetImagePieSliceRender` | 0x8231F3F8 | impl | 1 / 1 |
| `SetImageRotation` | 0x8231EAC0 | impl | 1 / 1 |
| `SetImageTexture` | 0x8231E9C8 | impl | 1 / 1 |
| `SetImageTextureCoordinates` | 0x8231EC78 | impl | 1 / 1 |
| `SetImageTextureTransience` | 0x8231EFE0 | impl | 3 / 2 |
| `SetImageTiling` | 0x8231EE98 | impl | 1 / 1 |
| `SetMinimapBorder` | 0x82320C28 | impl | 1 / 1 |
| `SetMinimapOwner` | 0x82320B10 | impl | 1 / 1 |
| `SetMinimapRadius` | 0x82320D20 | **stub** | 0 |
| `SetMovieEndCallback` | 0x82323BB0 | impl | 1 / 1 |
| `SetMovieFile` | 0x82323708 | impl | 1 / 1 |
| `SetPlayerPDAWidget` | 0x82321D40 | impl | 3 / 1 |
| `SetSpriteFrame` | 0x82323560 | impl | 1 / 1 |
| `SetSpriteFrameSize` | 0x82323258 | impl | 1 / 1 |
| `SetSpriteTexture` | 0x82323048 | impl | 1 / 1 |
| `SetSpriteTextureSize` | 0x82323148 | impl | 1 / 1 |
| `SetTextFont` | 0x8231F820 | impl | 1 / 1 |
| `SetTextJustification` | 0x8231FBD8 | impl | 1 / 1 |
| `SetTextScale` | 0x8231FDE0 | impl | 1 / 1 |
| `SetTextText` | 0x8231F670 | impl | 1 / 1 |
| `SetTextWrapping` | 0x8231F8F0 | impl | 2 / 1 |
| `SetWidgetAnchoring` | 0x8231D740 | impl | 1 / 1 |
| `SetWidgetChild` | 0x8231E128 | impl | 1 / 1 |
| `SetWidgetColor` | 0x8231CE78 | impl | 2 / 1 |
| `SetWidgetCorrectedLocation` | 0x8231CCF8 | impl | 1 / 1 |
| `SetWidgetFullscreen` | 0x8231E4D0 | impl | 1 / 1 |
| `SetWidgetIgnoresPause` | 0x8231D2E8 | impl | 1 / 1 |
| `SetWidgetLocation` | 0x8231CA30 | impl | 3 / 1 |
| `SetWidgetSleep` | 0x8231D4E0 | impl | 1 / 1 |
| `SetWidgetUpdateCallback` | 0x8231DDA0 | impl | 1 / 1 |
| `SetWidgetUseNewRescale` | 0x8231E840 | impl | 4 / 4 |
| `SetWidgetUseResolutionCorrection` | 0x8231E780 | impl | 1 / 1 |
| `SetWidgetViewport` | 0x8231DE98 | impl | 2 / 2 |
| `SetWidgetVisible` | 0x8231D168 | impl | 2 / 1 |
| `SplitText` | 0x8231FF68 | impl | 1 / 1 |
| `StopMovie` | 0x823239D0 | impl | 1 / 1 |
| `UpdatePdaBlip` | 0x82324538 | impl | 2 / 1 |

### Graphics

| Native | Address | Status | Calls |
|---|---|---|---|
| `AA.SetThreshold` | 0x8231A310 | impl | 0 |
| `Atmosphere.Begin` | 0x82319248 | impl | 11 / 10 |
| `Atmosphere.Change` | 0x82318900 | **stub** | 0 |
| `Atmosphere.ChangeLineRegionSetting` | 0x82318988 | impl | 15 / 9 |
| `Atmosphere.EnableImmediatelyChangeMode` | 0x82318D28 | impl | 2 / 1 |
| `Atmosphere.End` | 0x82319288 | impl | 11 / 10 |
| `Atmosphere.GetColorValue` | 0x82318ED0 | **stub** | 0 |
| `Atmosphere.GetCurrentSetting` | 0x82318CB8 | **stub** | 0 |
| `Atmosphere.GetIntValue` | 0x823190B0 | **stub** | 0 |
| `Atmosphere.GetLineRegion` | 0x82318BB0 | **stub** | 0 |
| `Atmosphere.GetLineRegionSetting` | 0x82318B40 | **stub** | 0 |
| `Atmosphere.GetValue` | 0x82318DA0 | impl | 3 / 1 |
| `Atmosphere.IsInterpolating` | 0x823191E8 | impl | 1 / 1 |
| `Atmosphere.Restore` | 0x82318C60 | **stub** | 0 |
| `Atmosphere.SetAmbientColor` | 0x82319648 | impl | 1 / 1 |
| `Atmosphere.SetAmbientCube` | 0x823196E0 | impl | 1 / 1 |
| `Atmosphere.SetAtmosphere` | 0x82319B58 | **stub** | 0 |
| `Atmosphere.SetBetaMieMultiplier` | 0x82319A38 | impl | 1 / 1 |
| `Atmosphere.SetBetaRayMultiplier` | 0x823199A8 | impl | 1 / 1 |
| `Atmosphere.SetColorValue` | 0x82318FA0 | impl | 78 / 8 |
| `Atmosphere.SetExtinctionMultiplier` | 0x82319918 | impl | 1 / 1 |
| `Atmosphere.SetHaze` | 0x82319BE0 | **stub** | 0 |
| `Atmosphere.SetHenyeyGreensteinConst` | 0x82319AC8 | impl | 1 / 1 |
| `Atmosphere.SetInscatteringMultiplier` | 0x82319888 | impl | 1 / 1 |
| `Atmosphere.SetIntValue` | 0x82319150 | impl | 0 |
| `Atmosphere.SetLightAngle` | 0x823195E0 | **stub** | 0 |
| `Atmosphere.SetLightIntensity` | 0x82319488 | impl | 1 / 1 |
| `Atmosphere.SetLightModifier` | 0x82319518 | **stub** | 0 |
| `Atmosphere.SetParticlesPerSecond` | 0x8231A368 | **stub** | 0 |
| `Atmosphere.SetRainDensity` | 0x8231A428 | **stub** | 0 |
| `Atmosphere.SetRainSpeed` | 0x8231A3C8 | **stub** | 0 |
| `Atmosphere.SetRimColor` | 0x82319798 | **stub** | 0 |
| `Atmosphere.SetSky` | 0x828280B0 | no-op | 5 / 2 |
| `Atmosphere.SetTime` | 0x82319368 | impl | 1 / 1 |
| `Atmosphere.SetTimeSpeed` | 0x823193F8 | impl | 1 / 1 |
| `Atmosphere.SetTurbinity` | 0x823197F8 | **stub** | 0 |
| `Atmosphere.SetValue` | 0x82318E40 | impl | 109 / 9 |
| `Atmosphere.SetWindDirection` | 0x82319C68 | **stub** | 0 |
| `Bloom.SetAdaptiveLuminancePercent` | 0x82319F90 | **stub** | 0 |
| `Bloom.SetAdaptiveLuminanceScale` | 0x8231A020 | **stub** | 0 |
| `Bloom.SetAmount` | 0x82319E70 | **stub** | 0 |
| `Bloom.SetBlurRadius` | 0x82319D50 | impl | 1 / 1 |
| `Bloom.SetMultiplier` | 0x82319E10 | impl | 1 / 1 |
| `Bloom.SetTargetLuminance` | 0x82319F00 | **stub** | 0 |
| `Bloom.SetThreshold` | 0x82319DB0 | impl | 1 / 1 |
| `Camera.RestoreFocusParams` | 0x82318758 | impl | 5 / 4 |
| `Camera.RestoreFovParams` | 0x823184E8 | impl | 3 / 2 |
| `Camera.RestoreNearFar` | 0x823182F0 | impl | 3 / 3 |
| `Camera.SetFocusParams` | 0x823185B8 | impl | 5 / 3 |
| `Camera.SetFovParams` | 0x823183C0 | impl | 2 / 2 |
| `Camera.SetLodParams` | 0x82318828 | **stub** | 0 |
| `Camera.SetNearFar` | 0x823181C0 | impl | 3 / 2 |
| `Contrast.SetLimit` | 0x8231A120 | impl | 1 / 1 |
| `Contrast.SetMultiplier` | 0x8231A180 | impl | 1 / 1 |
| `Effect.AmbientSides` | 0x8231A6D0 | impl | 0 |
| `Effect.AmbientTop` | 0x8231A4F0 | impl | 0 |
| `Effect.CameraFade` | 0x8231A488 | impl | 2 / 1 |
| `Effect.Terrain` | 0x8231A5D0 | impl | 3 / 3 |
| `FuelTrail.Extinguish` | 0x828280B0 | no-op | 0 |
| `FuelTrail.Ignite` | 0x828280B0 | no-op | 0 |
| `FuelTrail.Put` | 0x8231A7B0 | **stub** | 0 |
| `GetScreenRatio` | 0x82317DD8 | **stub** | 0 |
| `GetShadowBaseDistance` | 0x823180A0 | impl | 2 / 1 |
| `Grainy.SetGrainOpacity` | 0x8231A2B0 | **missing** | 0 |
| `InitTinyGeometry` | 0x82318100 | impl | 1 / 1 |
| `Monochrome.SetGradient` | 0x8231A1E0 | impl | 2 / 1 |
| `MotionBlur.SetVelocityMultiplier` | 0x8231A0B0 | **missing** | 0 |
| `ReloadShaders` | 0x82317EC8 | **stub** | 0 |
| `ScreenShot` | 0x82317B18 | **stub** | 0 |
| `SetBoundaryEffect` | 0x8231A860 | impl | 3 / 2 |
| `SetGamma` | 0x82317F78 | impl | 1 / 1 |
| `SetNumFrameSync` | 0x82317B70 | **stub** | 0 |
| `SetScreenRatio` | 0x82317BE8 | **stub** | 0 |
| `SetShadowBaseDistance` | 0x82318038 | impl | 4 / 2 |
| `ShowTinyGeometryObject` | 0x82318130 | **stub** | 0 |

### Sound

| Native | Address | Status | Calls |
|---|---|---|---|
| `ActivateFactionRegionMusic` | 0x82341DB8 | impl | 1 / 1 |
| `AddCueToMusicSourcePlaylist` | 0x82342650 | impl | 1 / 1 |
| `AddFactionMusic` | 0x82341858 | impl | 2 / 1 |
| `AddFadeCategory` | 0x828280B0 | no-op | 0 |
| `AddMusicSourcePlaylist` | 0x823423A0 | impl | 1 / 1 |
| `AddMusicState` | 0x82342130 | impl | 29 / 1 |
| `AddMusicTransition` | 0x823422A0 | impl | 33 / 1 |
| `AddPitchCategory` | 0x828280B0 | no-op | 0 |
| `AddSourceMusicEntryState` | 0x82341E88 | impl | 1 / 1 |
| `BindMusicCue` | 0x82341350 | impl | 2 / 1 |
| `ClearFadeCategories` | 0x82343768 | impl | 0 |
| `ClearMusicCues` | 0x823414A8 | impl | 1 / 1 |
| `ClearMusicSourcePlaylist` | 0x82342498 | impl | 1 / 1 |
| `ClearPitchCategories` | 0x828280B0 | no-op | 0 |
| `ClearSourceMusicEntryStates` | 0x82341F30 | impl | 1 / 1 |
| `ClearSourceMusicTransitions` | 0x828280B0 | no-op | 1 / 1 |
| `CloseStreamFile` | 0x82343E38 | impl | 0 |
| `CueAmbience` | 0x82342F28 | impl | 2 / 2 |
| `CueSound` | 0x82340F08 | impl | 76 / 29 |
| `DefineReverbPreset` | 0x823430B0 | impl | 1 / 1 |
| `FadeCategoryDown` | 0x823437B8 | impl | 1 / 1 |
| `FadeCategoryUp` | 0x82343898 | impl | 1 / 1 |
| `ForceActionTransition` | 0x823436A0 | impl | 0 |
| `GetAudioDir` | 0x82343EA0 | impl | 1 / 1 |
| `GetCategoryPitch` | 0x82343B78 | impl | 0 |
| `GetCategoryVolume` | 0x82343950 | impl | 0 |
| `GetMaxDuration` | 0x823436E0 | impl | 0 |
| `IsActionLevelLockedMusic` | 0x82341C30 | impl | 0 |
| `IsDynamicMusic` | 0x82341720 | impl | 1 / 1 |
| `IsFactionLockedMusic` | 0x82341A00 | impl | 1 / 1 |
| `LoadBank` | 0x82342758 | impl | 0 |
| `LoadBankWithCallback` | 0x82342C20 | impl | 1 / 1 |
| `LoadSoundBank` | 0x823428B0 | impl | 0 |
| `LoadTempBank` | 0x82342AC0 | impl | 1 / 1 |
| `LoadWaveBank` | 0x82342938 | impl | 0 |
| `LockActionLevelMusic` | 0x82341BB0 | impl | 10 / 5 |
| `LockFactionMusic` | 0x82341980 | impl | 4 / 1 |
| `LockListenerPosition` | 0x823412D8 | impl | 4 / 1 |
| `OpenStreamFile` | 0x82343DA0 | impl | 1 / 1 |
| `OverrideUserMusic` | 0x82343F00 | impl | 0 |
| `PauseSound` | 0x823410C0 | impl | 0 |
| `PitchCategoryActivate` | 0x823439E0 | impl | 1 / 1 |
| `PitchCategoryDeactivate` | 0x82343AC0 | impl | 1 / 1 |
| `RegisterReadyCallback` | 0x82343D18 | impl | 1 / 1 |
| `RemoveMusicSourcePlaylist` | 0x82342570 | impl | 0 |
| `RequestAmbienceBank` | 0x82342D88 | impl | 1 / 1 |
| `RestoreUserMusic` | 0x82343F30 | impl | 0 |
| `SetActionLevelsMusic` | 0x82341A88 | impl | 7 / 5 |
| `SetActionThresholdsMusic` | 0x82341F68 | impl | 4 / 1 |
| `SetCategoryPitch` | 0x82341238 | impl | 0 |
| `SetCategoryVolume` | 0x82341198 | impl | 0 |
| `SetCinematicMode` | 0x828280B0 | no-op | 0 |
| `SetDynamicMusic` | 0x82341678 | impl | 9 / 5 |
| `SetFactionMusic` | 0x82341900 | impl | 2 / 1 |
| `SetHijackMusic` | 0x82342080 | impl | 1 / 1 |
| `SetHostilityDecayRateMusic` | 0x82341CB8 | impl | 0 |
| `SetLowPassFilter` | 0x823434C0 | impl | 0 |
| `SetLowPassFilterSettings` | 0x82343428 | impl | 0 |
| `SetMasterVolume` | 0x82343FB8 | impl | 5 / 2 |
| `SetMessageFiltering` | 0x82343030 | impl | 0 |
| `SetPauseFilter` | 0x82343C98 | impl | 0 |
| `SetReverb` | 0x823433B0 | impl | 1 / 1 |
| `SetReverbPreset` | 0x82343330 | impl | 2 / 1 |
| `SetRootFactionRegionMusic` | 0x82341D28 | impl | 1 / 1 |
| `SetSourceEnterMusic` | 0x828280B0 | no-op | 0 |
| `SetSourceExitMusic` | 0x828280B0 | no-op | 0 |
| `SetSourceMusic` | 0x82341E08 | impl | 1 / 1 |
| `SetSourceMusicTransition` | 0x828280B0 | no-op | 1 / 1 |
| `SetStreamBlockDumping` | 0x82342E38 | impl | 0 |
| `SetSurvivalMode` | 0x82343538 | impl | 2 / 1 |
| `SetSystemPause` | 0x82343C08 | impl | 0 |
| `SetTimerUpdateMusic` | 0x823417B0 | impl | 2 / 1 |
| `SetVehicleEngineBoost` | 0x823435C8 | impl | 3 / 1 |
| `SilenceAmbience` | 0x82342EB0 | impl | 0 |
| `StopAmbience` | 0x82342FB0 | impl | 2 / 2 |
| `StopAndFlushAllSounds` | 0x82343F60 | impl | 2 / 2 |
| `StopSound` | 0x82340FE8 | impl | 25 / 13 |
| `TestCueSound` | 0x82340CD0 | impl | 0 |
| `TestPauseSound` | 0x82340E50 | impl | 0 |
| `TestStopSound` | 0x82340D98 | impl | 0 |
| `TransitionMusic` | 0x82341570 | impl | 23 / 4 |
| `UnloadBank` | 0x82342818 | impl | 0 |
| `UnloadBankWithCallback` | 0x82342CD8 | impl | 1 / 1 |
| `UnloadSoundBank` | 0x823429C0 | impl | 0 |
| `UnloadTempBank` | 0x82342B70 | impl | 1 / 1 |
| `UnloadWaveBank` | 0x82342A40 | impl | 0 |
| `_GetLibVersion` | 0x82344050 | impl | 3 / 3 |
| `_SummonEd` | 0x828280B0 | no-op | 0 |

### ObjectFilter

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddObject` | 0x823587B0 | impl | 7 / 4 |
| `ClearAssociation` | 0x82358C60 | **stub** | 0 |
| `ClearFilter` | 0x82358748 | **stub** | 0 |
| `ClearObjects` | 0x82358A40 | **stub** | 0 |
| `ClearRelation` | 0x82358DD8 | **stub** | 0 |
| `Copy` | 0x82358668 | impl | 2 / 2 |
| `Create` | 0x82358638 | impl | 15 / 13 |
| `Eval` | 0x82358E50 | impl | 1 / 1 |
| `GetCoopPlayerGuid` | 0x82358ED8 | impl | 2 / 2 |
| `GetObjects` | 0x823588F0 | impl | 12 / 7 |
| `RemoveObject` | 0x82358868 | impl | 8 / 3 |
| `SetAssociation` | 0x82358B70 | **stub** | 0 |
| `SetFilter` | 0x823586C8 | impl | 11 / 10 |
| `SetRelation` | 0x82358CC8 | **stub** | 0 |
| `UsePlayers` | 0x82358AD8 | impl | 1 / 1 |
| `_GC` | 0x823585D8 | **stub** | 0 |

### Net

| Native | Address | Status | Calls |
|---|---|---|---|
| `ApplyCachedFactionRelations` | 0x8232B210 | **stub** | 1 / 1 |
| `AutoClient` | 0x823285F8 | impl | 1 / 1 |
| `AutoLobby` | 0x82328598 | impl | 1 / 1 |
| `AutoServer` | 0x82328658 | impl | 1 / 1 |
| `BeginLayerEventGroup` | 0x8232B068 | impl | 1 / 1 |
| `ConnectToServer` | 0x82328920 | **stub** | 5 / 2 |
| `DialogBoxMustBeSignInToLive` | 0x8232D2F8 | **stub** | 0 |
| `DialogBoxPlayLocal` | 0x8232D198 | **stub** | 0 |
| `DialogBoxPlayOffline` | 0x8232D198 | **stub** | 0 |
| `DoneReloadingLayers` | 0x8232E098 | impl | 6 / 6 |
| `EndLayerEventGroup` | 0x8232B0E0 | impl | 1 / 1 |
| `EnterFriendsLobby` | 0x82328728 | **stub** | 1 / 1 |
| `EnterLobby` | 0x82328830 | **stub** | 2 / 2 |
| `ExitFriendsLobby` | 0x823287B8 | **stub** | 1 / 1 |
| `GetHostName` | 0x823286C0 | **stub** | 2 / 2 |
| `GrantAchievement` | 0x8232B158 | impl | 3 / 1 |
| `HasPlayerUnlockedCode` | 0x8232DE30 | impl | 2 / 1 |
| `IsActive` | 0x823283B8 | impl | 21 / 12 |
| `IsClient` | 0x82328478 | impl | 113 / 36 |
| `IsConnectedToInternet` | 0x823282B0 | impl | 1 / 1 |
| `IsDedicated` | 0x82328538 | impl | 0 |
| `IsEnabled` | 0x82328360 | impl | 0 |
| `IsLobby` | 0x82328418 | impl | 0 |
| `IsMatchmakingInternet` | 0x8232D068 | impl | 5 / 1 |
| `IsMultiplayer` | 0x82328308 | impl | 10 / 4 |
| `IsOnlineConnected` | 0x8232D0E8 | impl | 2 / 1 |
| `IsOnlineEnabled` | 0x8232D068 | impl | 0 |
| `IsPlatformConnected` | 0x82328258 | impl | 1 / 1 |
| `IsReadyToTether` | 0x8232E120 | impl | 1 / 1 |
| `IsServer` | 0x823284D8 | impl | 200 / 54 |
| `KickPlayer` | 0x8232B1D0 | **stub** | 0 |
| `LoadMissionSpiel` | 0x8232D370 | impl | 1 / 1 |
| `QuitGame` | 0x82328C40 | impl | 3 / 2 |
| `ResetServerList` | 0x823288A8 | **stub** | 0 |
| `SendCustomEvent` | 0x8232CC78 | impl | 147 / 41 |
| `SendEvent_AddDangerousBuilding` | 0x8232B2D8 | impl | 1 / 1 |
| `SendEvent_AddHqPdaBlip` | 0x8232C630 | impl | 1 / 1 |
| `SendEvent_AddMarkerObjective` | 0x82329428 | impl | 14 / 8 |
| `SendEvent_AddObjective` | 0x828280B0 | no-op | 0 |
| `SendEvent_AddPDAMission` | 0x8232C1F8 | impl | 2 / 1 |
| `SendEvent_AddPdaObjective` | 0x82329768 | impl | 1 / 1 |
| `SendEvent_AddPmcPdaBlip` | 0x8232C9C8 | impl | 1 / 1 |
| `SendEvent_AddRadarObjective` | 0x823290C0 | impl | 3 / 2 |
| `SendEvent_AddRandomDangerousBuilding` | 0x8232B620 | impl | 1 / 1 |
| `SendEvent_AddSupportItem` | 0x8232A878 | impl | 1 / 1 |
| `SendEvent_BatchUnlockFanfare` | 0x8232BD48 | impl | 2 / 1 |
| `SendEvent_CardFanfare` | 0x8232B888 | impl | 1 / 1 |
| `SendEvent_ClearObjectiveTraySlot` | 0x8232ADD0 | impl | 1 / 1 |
| `SendEvent_CloseFanfare` | 0x8232A450 | impl | 1 / 1 |
| `SendEvent_EnableHeroWeapons` | 0x8232B278 | impl | 0 |
| `SendEvent_Fanfare` | 0x82329FB8 | impl | 1 / 1 |
| `SendEvent_ForceClientTether` | 0x8232BF58 | impl | 1 / 1 |
| `SendEvent_HVTFanfare` | 0x8232BA58 | impl | 1 / 1 |
| `SendEvent_HideMovie` | 0x8232AFF8 | impl | 1 / 1 |
| `SendEvent_JoinPOForceRequest` | 0x8232DF60 | impl | 1 / 1 |
| `SendEvent_ObjectiveMessage` | 0x8232A4D0 | impl | 2 / 2 |
| `SendEvent_PursuitMessage` | 0x8232BFC8 | impl | 3 / 1 |
| `SendEvent_RecruitsUnlocked` | 0x8232DC80 | impl | 5 / 1 |
| `SendEvent_RemoveDangerousBuilding` | 0x8232B3C0 | impl | 1 / 1 |
| `SendEvent_RemoveHqPdaBlip` | 0x8232C8C8 | impl | 1 / 1 |
| `SendEvent_RemoveMarkerObjective` | 0x82329B08 | impl | 18 / 9 |
| `SendEvent_RemoveObjective` | 0x828280B0 | no-op | 1 / 1 |
| `SendEvent_RemovePDAMission` | 0x8232C510 | impl | 2 / 1 |
| `SendEvent_RemovePdaObjective` | 0x82329A48 | impl | 1 / 1 |
| `SendEvent_RemovePmcPdaBlip` | 0x8232CBD0 | impl | 1 / 1 |
| `SendEvent_RemoveRadarObjective` | 0x82329968 | impl | 3 / 3 |
| `SendEvent_RemoveSupportItem` | 0x8232A8D8 | impl | 1 / 1 |
| `SendEvent_RequestPosition` | 0x8232AA60 | impl | 1 / 1 |
| `SendEvent_RevivePlayer` | 0x8232A938 | impl | 2 / 1 |
| `SendEvent_SetObjectiveTraySlotImage` | 0x8232AC18 | impl | 1 / 1 |
| `SendEvent_SetObjectiveTraySlotText` | 0x8232AAA8 | impl | 2 / 1 |
| `SendEvent_SetOccupiedDangerousBuilding` | 0x8232B500 | impl | 1 / 1 |
| `SendEvent_ShowMessage` | 0x82328CB8 | impl | 1 / 1 |
| `SendEvent_ShowMovie` | 0x8232AF00 | impl | 1 / 1 |
| `SendEvent_Support` | 0x8232A5F8 | impl | 1 / 1 |
| `SendEvent_TeleportPlayer` | 0x82329BC8 | impl | 1 / 1 |
| `SendEvent_TeleportPlayerToHardPoint` | 0x82329D20 | **stub** | 1 / 1 |
| `SendEvent_TextFanfare` | 0x8232B740 | impl | 1 / 1 |
| `SendEvent_UnlockFanfare` | 0x8232BBC8 | impl | 1 / 1 |
| `SetBriefingCheapCinematic` | 0x8232DA50 | impl | 5 / 1 |
| `SetBriefingInterior` | 0x8232D5E8 | impl | 4 / 2 |
| `SetBriefingStarters` | 0x8232D6E0 | impl | 2 / 1 |
| `SetLastHeroTeleportLocation` | 0x82329EC0 | impl | 1 / 1 |
| `SetLoadingScreen` | 0x8232DB28 | impl | 8 / 5 |
| `SetPursuitReportingState` | 0x8232C0E8 | impl | 4 / 1 |
| `SetShootingGalleryBorder` | 0x8232DBE0 | impl | 1 / 1 |
| `SetTutorialMessage` | 0x8232DFC0 | impl | 2 / 1 |
| `ShouldPlayOnline` | 0x8232D140 | **stub** | 0 |
| `StartServer` | 0x82328AA0 | **stub** | 2 / 2 |
| `Stop` | 0x82328BC8 | **stub** | 2 / 1 |
| `UnloadMissionSpiel` | 0x8232D508 | impl | 1 / 1 |
| `UpdatePresence` | 0x8232DE90 | impl | 0 |

### math

| Native | Address | Status | Calls |
|---|---|---|---|
| `CrossProduct` | 0x82327B98 | impl | 0 |
| `GetXZHeading` | 0x823279E0 | impl | 8 / 8 |
| `Length` | 0x82327C58 | impl | 4 / 3 |
| `Normalize` | 0x82327AA8 | impl | 30 / 17 |
| `PolarToRect` | 0x82327CD8 | impl | 1 / 1 |
| `abs` | 0x82327538 | impl | 22 / 10 |
| `ceil` | 0x823275C0 | impl | 4 / 3 |
| `deg` | 0x82327788 | impl | 0 |
| `exp` | 0x823277D0 | impl | 0 |
| `floor` | 0x82327578 | impl | 26 / 14 |
| `max` | 0x82327680 | impl | 24 / 13 |
| `min` | 0x823276E0 | impl | 20 / 17 |
| `pow` | 0x82327818 | impl | 2 / 2 |
| `rad` | 0x82327740 | impl | 1 / 1 |
| `randf` | 0x82327948 | impl | 52 / 17 |
| `randi` | 0x82327878 | impl | 69 / 27 |
| `round` | 0x82327610 | impl | 0 |

### Camera

| Native | Address | Status | Calls |
|---|---|---|---|
| `Blend` | 0x82317828 | impl | 2 / 2 |
| `Follow` | 0x823176B0 | impl | 0 |
| `GetFOV` | 0x82317058 | **stub** | 0 |
| `GetPitch` | 0x82316C40 | **stub** | 0 |
| `GetYaw` | 0x82316AD8 | impl | 3 / 2 |
| `Hold` | 0x823174F0 | impl | 2 / 2 |
| `SetFOV` | 0x82316FC0 | **stub** | 0 |
| `SetLookAt` | 0x823172E0 | impl | 3 / 2 |
| `SetPitch` | 0x82316D10 | impl | 1 / 1 |
| `SetPosition` | 0x82317118 | impl | 2 / 1 |
| `SetShot` | 0x82317990 | impl | 1 / 1 |
| `SetYaw` | 0x82316BA8 | impl | 5 / 4 |
| `Shake` | 0x82316E20 | impl | 7 / 4 |
| `StopBlending` | 0x82316DA8 | impl | 1 / 1 |

### Junk

| Native | Address | Status | Calls |
|---|---|---|---|
| `ActivateAlarm` | 0x823272D8 | impl | 0 |
| `CreateRegion` | 0x82326B10 | **stub** | 0 |
| `DescribeGuid` | 0x828280B0 | no-op | 0 |
| `DrawPath` | 0x828280B0 | no-op | 1 / 1 |
| `DumpAssetMemory` | 0x828280B0 | no-op | 0 |
| `DumpAssets` | 0x828280B0 | no-op | 0 |
| `DumpAssetsDiff` | 0x828280B0 | no-op | 0 |
| `DumpMemory` | 0x828280B0 | no-op | 0 |
| `DumpStats` | 0x828280B0 | no-op | 0 |
| `DumpTextures` | 0x828280B0 | no-op | 0 |
| `FormatTime` | 0x82327058 | impl | 2 / 2 |
| `GetModelBBoxExtents` | 0x82326F18 | **stub** | 0 |
| `InstallToHDD` | 0x828280B0 | no-op | 1 / 1 |
| `IsInstallable` | 0x823272B0 | impl | 1 / 1 |
| `LoadData` | 0x828280B0 | no-op | 0 |
| `LoadFunctions` | 0x828280B0 | no-op | 0 |
| `LoadScript` | 0x828280B0 | no-op | 0 |
| `Search` | 0x828280B0 | no-op | 0 |
| `SetQGrey` | 0x828280B0 | no-op | 0 |
| `SpawnHomingProjectile` | 0x823268E0 | **stub** | 0 |
| `SpawnWithModel` | 0x82326DA8 | **stub** | 0 |
| `Subdue` | 0x82326C70 | **stub** | 0 |
| `ToggleAlarm` | 0x82327380 | impl | 0 |
| `UseExistingInstall` | 0x828280B0 | no-op | 1 / 1 |

### ObjectState

| Native | Address | Status | Calls |
|---|---|---|---|
| `DebugStateMachine` | 0x828280B0 | no-op | 0 |
| `GetLinkGuid` | 0x823340E8 | impl | 7 / 1 |
| `GetStringHash` | 0x82334340 | impl | 3 / 2 |
| `PrintStateMachine` | 0x828280B0 | no-op | 0 |
| `SendDamage` | 0x82333F80 | impl | 1 / 1 |
| `SendMessage` | 0x82333EC0 | **stub** | 0 |
| `SetState` | 0x82334028 | **stub** | 0 |
| `StartEmitter` | 0x823341F0 | impl | 10 / 4 |
| `StopEmitter` | 0x82334298 | impl | 10 / 3 |

### Movie

| Native | Address | Status | Calls |
|---|---|---|---|
| `Pause` | 0x82327FD8 | **missing** | 0 |
| `Resume` | 0x82328030 | **missing** | 0 |
| `Start` | 0x82328088 | **missing** | 0 |
| `Stop` | 0x82327F90 | **missing** | 0 |

### Animation

| Native | Address | Status | Calls |
|---|---|---|---|
| `BindFaceAnimSet` | 0x82315CF8 | impl | 2 / 2 |
| `GetTranslationForStanceAndAction` | 0x823161A0 | **stub** | 0 |
| `PlayFaceAnim` | 0x82315FE0 | **stub** | 0 |
| `PlayFacialExpression` | 0x82316078 | impl | 5 / 1 |
| `SetUseBriefingLOD` | 0x823162B0 | impl | 2 / 1 |
| `UnbindFaceAnimSet` | 0x82315E68 | impl | 2 / 2 |

### VO

| Native | Address | Status | Calls |
|---|---|---|---|
| `AddSequence` | 0x82349690 | impl | 1 / 1 |
| `Cancel` | 0x82349230 | impl | 8 / 6 |
| `CancelAll` | 0x82349398 | impl | 3 / 2 |
| `Cue` | 0x82349000 | impl | 5 / 5 |
| `CueWithoutSubtitles` | 0x82349118 | impl | 5 / 2 |
| `Pause` | 0x82349400 | impl | 0 |
| `PauseAll` | 0x82349550 | impl | 0 |
| `RemoveSequence` | 0x823497B0 | impl | 1 / 1 |
| `SetCinematicMode` | 0x82349620 | impl | 5 / 2 |
| `Unpause` | 0x82349400 | impl | 0 |
| `UnpauseAll` | 0x82349550 | impl | 0 |

### Weapon

| Native | Address | Status | Calls |
|---|---|---|---|
| `GetClipAmmo` | 0x823499B0 | **stub** | 0 |
| `GetMaxClipAmmo` | 0x82349A58 | **stub** | 0 |
| `GetMaxReserveAmmo` | 0x82349CA0 | impl | 4 / 3 |
| `GetReserveAmmo` | 0x82349C08 | impl | 3 / 3 |
| `IsDesignator` | 0x82349EE0 | **stub** | 0 |
| `IsPrimary` | 0x82349F80 | **stub** | 0 |
| `Reload` | 0x82349E18 | **stub** | 0 |
| `SetClipAmmo` | 0x823498E0 | **stub** | 0 |
| `SetReserveAmmo` | 0x82349B48 | impl | 5 / 4 |

### String

| Native | Address | Status | Calls |
|---|---|---|---|
| `GetHash` | 0x82344080 | impl | 88 / 21 |

### Table

| Native | Address | Status | Calls |
|---|---|---|---|
| `Create` | 0x823463B8 | impl | 1 / 1 |
| `InsertI` | 0x82346448 | impl | 1 / 1 |

### Report

| Native | Address | Status | Calls |
|---|---|---|---|
| `Completed` | 0x82340A20 | impl | 1 / 1 |
| `Failed` | 0x82340AA0 | impl | 1 / 1 |
| `GetInfractions` | 0x823406B8 | impl | 1 / 1 |
| `Init` | 0x823405B8 | impl | 2 / 1 |
| `SetDelay` | 0x82340918 | impl | 3 / 1 |

### Disguise

| Native | Address | Status | Calls |
|---|---|---|---|
| `Init` | 0x82340B20 | impl | 1 / 1 |

### FactionZone

| Native | Address | Status | Calls |
|---|---|---|---|
| `Init` | 0x82340BF8 | impl | 1 / 1 |
