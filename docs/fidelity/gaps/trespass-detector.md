# The trespass detector

The faction zones' call to the scripts as the player walks into or out of
one. Ported 2026-12-28; takes over the trespass part of draft PR 1657 (and
of PR 1008 before it). **Not yet played.**

Class: Functional bug. Code: `crates/m2-game/src/trespass.rs`.

## What main did before

The faction manager hands the engine a callback
(`FactionZone.Init{ TresspasserCallback }`) and expects to be called at each
crossing. Two faults, each enough alone:

1. Nothing in the port called it: there was no detector.
2. It never reached the engine's library. The zones' own script is a module
   that is also named `FactionZone`, and `Mission::new` makes every module a
   global over the library of that name. The manager's call went to the
   module's `Init`, which takes no callback.

The trespass icon by the radar is separate (the zones' own script, by
boundary events) and worked already. It is unchanged.

## The original, and the port now

| Behaviour | Original | Evidence | Port |
|---|---|---|---|
| When it looks | Once a frame, before the frame's script step and its events; not in a frame that gives the game no time | Recovered code: `Game_FrameUpdate` 0x8221E340 calls `Ai_FrameUpdate` 0x822F7E28, then `Script_Tick` 0x8230A1E8; `AiMgr_Update` 0x822F8010 clears the flag 0x8345CA08 the snapshot needs | the same |
| Which zones | Those awake; a zone going to sleep or away holds nobody | Recovered code: `FactionZone_OnActivate` 0x82400940, `_OnDeactivate` 0x82400A98 | the same |
| Inside | Her x and z in the outline; height plays no part | Recovered code: `FactionZone_MaskAt` 0x822F0778, `Volume_ContainsXZ` 0x821AEE90 | the same (`Region::contains`) |
| Zones of one faction | Share one bit: from one straight into another is no crossing | Recovered code: table 0x8364C5A8 | the same |
| What is called | For each changed bit, the callback with (her character, entered, the faction's guid) | Recovered code: `Player_RideSnapshot` 0x822F7B30 | the same |
| The faction's guid | The faction template's, which the manager compares with `Pg.GetGuidByName` of its template name | Recovered data: the 11 zones' records and the template names; the manager's script | the same: the port's guid for that template |
| Several at once | The calls are queued on a stack and made last queued first, so the highest bit first | Recovered code: `ScriptCallback_Invoke` 0x82309000, `Script_PCall` 0x82309378, `Script_RunQueuedCalls` 0x8230A4C0 | the same |
| No callback set | The mask is still kept, so setting one while inside tells nothing | Recovered code: 0x822F7B30 | the same |
| Which `FactionZone` the manager gets | The library: a module is bound only in the modules that import it, and the manager does not import this one | Recovered code: [script-host.md](../script-host.md), "Modules"; recovered data: the manager's script | the manager's module is given the library; the global stays the module |

Corrected against draft 1657: it passed the hash of the faction's name as its
guid (the manager then finds no faction and the callback fails), told the
lowest bit first, counted sleeping zones, looked while the world stood still,
walked every object each tick, and left fault 2 in place.

Recovered data, on the 360 archive: there are 11 zones, all in contracts' and
regions' state layers. Each has its own hibernation `Distance`, and at
1.2 x `Distance` every one is awake at least 260 m before her nearest way
into it. So walking or driving, sleep never cuts a zone short.

## Inferred

- **Place of a rider:** the port takes the vehicle's place, as its other
  boundary tests do. The 360 takes her own, which follows her seat; the two
  differ by the seat's offset in the vehicle.
- **Order of the bits** when zones of two factions wake in one frame: by
  guid here; on the 360 by the order of its wakes. It shows only if she
  crosses both in one frame.

## Not ported

- **No mind awake:** the 360 also skips the look while no AI mind is awake
  (0x83459140 below 1, in 0x822F8010) and catches up when there is one. The
  script world does not know the count, so the port looks all the same.
- **The byte +0x62 of the settings at 0x83134130**, which skips the whole AI
  frame when set. **Unknown** what sets it.
- **The second player** of a co-op game. Co-op is parked.
- **The soldiers' trespass mark** (`Percept_UpdateTrespass` 0x822D5AB8): what
  reads it is still open ([economy.md](../economy.md)).
- **Across a load:** the 360 keeps the mask for as long as the program runs;
  the port starts each session's at none. What the 360 tells as a level is
  taken down is **Unknown**.

## Verification

- Tests, `trespass.rs`: ten, on made-up zones and stand-in scripts. With
  each behaviour taken out in turn (13 changes) at least one fails.
- Compared with the 360's code, scripts and data by reading. No recording of
  the original and no Xenia run was compared.
- **Play check needed:** in ChiCon001, on a run with no zone entered yet, go
  into the red area on the map. Fiona must say one of her lines about the
  faction's zone. Leave and come back within 60 s: no second line. The log
  has `trespass: entered a zone of ..., callback called` and `left` once per
  crossing, never `callback failed`.
