# Player death and recovery

This page says which parts of dying, healing, respawning and retrying the
360 engine does, and which the scripts do. It maps the engine pieces the
port did not yet cite.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `death-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Health change, death under 0.01, the object-death queue | 0x822889F8, 0x8217D8A0, 0x82289F40 | `m2-alpha` `death.rs`, `combat.rs` |
| Health clamp floor (3 alone, 1 in co-op), survival mode, its beat and blur | 0x822889F8, 0x8243AED8, 0x82439B18, 0x82439B98 | `combat.rs` |
| The scripts' death flow: contract cancelled, Retry, sickbay, $10,000 medevac | scripts (`MrxPlayer`, `MrxTaskContract`) | `death.rs`, `mission.rs` |
| `Object.Revive`, `Object.SetHealth`, `Player.SetHealthClamp`, `Player.SetSurvivalMode` | 0x823300F8, 0x8232E6A8, 0x8233D110, 0x8233D030 | `m2-game` `api.rs` |
| Retry save and load (`Pg.SaveGame("retry")`, `Pg.LoadIsRetry`) | 0x8230C880, 0x823389F8 | `mission.rs`, `save_record.rs` |
| Boundary death (`Player.IsBoundaryDeath`) | 0x8233D9A0 | `player_target.rs` |
| Fall damage and fall death (`FallDistanceDeath`) | 0x82205F20, schema 0x823EAE98 | `m2-engine` `on_foot.rs` |
| What a save holds (not position, health, weapons or the world) | 0x8239ACB0 | `save_record.rs` |

## Health and regen

The `Health` record (schema `Schema_Health` 0x823F41F0, table 0x83651320,
registered by `CompTable_Health` 0x823A67B0) has these fields:

- `Health` (default 100);
- `DamagePassThrough` (0.2);
- `DamageThreshhold`;
- `TickThreshold`;
- `TickDPS` (1).

The live value sits in `RuntimeHealth` (table 0x83656540,
`CompTable_RuntimeHealth` 0x823C1DA8). Traced.

No engine code that raises a player's health over time was found:

- none of the functions that read `RuntimeHealth`;
- not the per-player step (below);
- no regen string.

Inferred: the hero's healing is the scripts'. The hero module
(51728909) drives it with its own timers through `Object.SetHealth`. The
port already leaves the healing to the scripts when they run
(`Combat::scripted_health`). Its own 4 s and 25 a second fallback is
Invented and is used only without them.

### The hero script's healing (round 77; From samples)

The hero module (`51728909`) does all of the healing. The engine only
applies `Object.SetHealth`. Values:

- **Delay.** Every loss of health restarts a 7.5 s timer
  (`HealthDropped` rearms itself on each drop). In survival mode the
  timer is 4 s.
- **Each heal tick** adds 3% of the missing health (twice that while in
  a seat), at least 1 point, up to the maximum.
- **Ticks speed up while hurt.** The next tick comes after
  max(2.5 / amount, 0.3) s, using the amount before the 1-point floor.
  So with 90 missing, a tick of 2.7 comes every 0.93 s (about 2.9 a
  second). With 10 missing, a tick of 1 comes after 8.3 s. Healing slows
  sharply near full.
- **Survival mode.** A drop that leaves health under 10 starts survival
  mode, unless its cooldown is running:
  - a red fade (0.3 s);
  - invincible for 3 s (`Object.SetInvincible(..., "Survival")`);
  - then invincibility ends, the engine's survival mode goes on and the
    health clamp comes **off** (so the next big hit can kill), the
    screen fades back over 3 s, and healing starts after 4 s.
  - It ends when healing brings health back to 10 or more.
  - While the 3 s cooldown runs, a hit starts no heal timer.
  - The slow-motion step (`SetTimeScale`, factor 0.45) returns at once
    and does nothing in the shipped script.
- Outside survival mode the clamp is **on** (`SetupSurvivalSystem`).

The port runs this script when it is loaded (`Combat::scripted_health`).
The alpha's fallback (4 s, then 25 a second) is Invented and differs a
lot: the script heals slowly and in shrinking steps.

### Damage scaling (round 77; Traced)

`Damage_ApplyToHealth` (0x822889F8) changes a player's damage in four
ways. All are already in `combat.rs` except the second and third:

- **The clamp:** the floor is 3 alone and 1 in co-op (above).
- **Riding:** a player linked to a vehicle (`RiderLink` 0x836540FC)
  takes no damage unless bit 18 (0x40000) of her component 0x83653E8C
  is set. That is the same bit that lets her take a seat
  (`Seat_CanTake`). Inferred: exposed seats set it.
- **Damage kind 1** is multiplied by 0.25 when the health context's
  byte +0x14 is set. The 0.25 is a global (0x82B7C130) that the debug
  settings text can override (key 0x51C1A544, read in 0x822193D8).
  Open: which kind 1 is, and what sets +0x14.
- **Survival mode** (player +0x170): a hit with an attacker does 0.1 of
  its damage.

**Difficulty does nothing to damage.** The profile's `gameDifficulty`
(options +0x0E, record +0x7E, default 2) is written by the options setter
(0x8239B3C0) and copied to the console's title settings (0x8239CD40).
Traced: no other code reads byte +0x7E. `Options_Apply` (0x8239E338)
ignores it, and no script mentions difficulty. Inferred: it is a
leftover option with no effect in the shipped game. The port should not
scale damage by difficulty.

## Downed versus dead

The engine has no downed state for the player. Traced:

- **Alone.** The health clamp stops the hit at the floor and turns
  survival mode on. That is the near-death state: the beat, the blur and
  the time it gives.
- **When the clamp is off.** Health under 0.01 is death.
- **In co-op.** A dead partner is revived by the scripts
  (`[ContextAction.Revive]`; see `death.rs`). The engine's part is this:
  - `PlayerSlot_Step` (0x82439D88) watches each slot. When a slot's
    player stops being "alive" (0x82439CF0), a 60 s timer starts. With
    two or more players, the scripts' `StartTutorial` shows `CoopRevive`.
  - The network events `RequestPlayerRevive` (`Net_OnRevivePlayer`
    0x8249D190) and `TeleportHeroesToLocations` (`Net_OnTeleportPlayer`
    0x8249D350) are passed to the scripts (8D35CF13, `MrxPlayer`). Each
    takes the player out of their seat first (0x822A1280).
  - When the player is in one of four in-game states
    (`PlayerSlot_IsInGameState` 0x824393F8: `InGame` 0x57B5E35A and
    three others), each event also posts `WaitForStreaming`.
- **Placement.** `PlayerSlot_PlaceStep` (0x82439930) places a slot's
  player at a spawn point of kind 3 from a list (0x8243E780). It waits
  until the body is ready, then holds for 15 s before it may place again.
  Inferred: the co-op join and respawn placement.

## Respawn, checkpoints and retry

All of this is script code, and the port already runs it
(`death.rs`, `mission.rs`):

- the sickbay at "Sickbay Hero Respawn 1";
- the $10,000 medevac;
- the retry save at a contract's start;
- the fail fanfare's Retry.

No engine checkpoint system was found. The only checkpoint is the retry
save the scripts make. Traced: `Pg.LoadGame` (0x8230C880) loads `"retry"`
from the slot kept in memory (0x82F0EDF0 +0x4734).

## What a death or retry resets

Loading a save, the retry included, runs a world reset (0x8230C740)
before the scripts get their data. The same reset runs from 0x82210480
and from the co-op session step 0x8245F668. Traced, except where marked:

1. `AI_ResetForLoad` (0x822F8868). Every AI agent in the agent buckets
   (from 0x8364C9F8) not in state 2 is reset (0x822F3A60), and its
   queued items are cleared (0x822FA340).
2. Two flags (0x82F0BF24, 0x82F0BF18) are cleared.
3. The pursuit and faction defaults are restored (0x82236410, cited in
   `api.rs`).
4. The helicopter waves are stopped (0x8223B390).
5. `World_RemoveTransients` (0x82211670) runs:
   - It resets two systems (0x8220A6E8, 0x8220A838).
   - It runs a per-player step (0x82211598).
   - It sends to the removal queue (0x8357F9B8) every object with flag
     0x40 at +0x1A, unless that object's record (0x83656344) has flag
     0x1000000 at +0x9C (the round-pool flag; step 9 takes those).
   - Flag 0x40 marks what was made after the level was laid out. Its
     setters: the scripts' spawns (`Pg.Spawn`, `Pg.SpawnRelative`,
     `Pg.SpawnFromCamera`, `Junk.SpawnWithModel`,
     `Junk.SpawnHomingProjectile`, the air strikes' spawns), riders the
     engine seats (0x822439C0), thrown weapons in the hand (0x8227F368), projectiles
     (0x82298258), debris (0x82209B98), traffic (0x82265810), passers-by
     (0x8226C3C4), released pursuit vehicles (0x82236A94), heli waves
     (0x82239B60, 0x8223AD50) riders getting out (0x822A27DC), and two not named (0x8227F0C0, 0x8228F2BC).
   - The per-player step (0x82211598) first clears flag 0x40 on each
     player and on everything linked under her (0x83656008), all the way
     down, so she and what she holds stay.
   - The two system resets are the hidden debris (0x8220A6E8) and four
     debris pools (0x8220A838).
6. Each entry of a table of 0x550-byte records (count 0x82ECAE24) is
   reset by 0x821F0558. Open: vector code, not readable.
7. `Camera_ResetModifiers` (0x824BB868) runs on five camera slots. Each
   slot's modifier is stepped, and its values and flags are zeroed.
8. Every joined player is taken out of their seat (0x822A1280) and out of
   survival mode (0x8243AED8).
9. `World_ClearRemovalList` (0x822975E0) sends every object in the list
   at 0x82F12E18 (16-byte entries, 0x500 bytes, so at most 80) to the
   removal queue. It clears their flag 0x1000000 at +0x9C and empties
   the list. The list is the round pool
   ([round-pool-and-seekers.md](round-pool-and-seekers.md)).
10. The effects library is reset through its slot 9 (0x83133E7C).
    Inferred: running effects are dropped.

The rest survives, unless the scripts' save data puts it back. From the
save record (`save_record.rs`), that means:

- cash;
- fuel;
- character, upgrade and costume;
- options;
- the contract;
- the scripts' story data.

Position, health, weapons and the world are not in the save. They come
from the scripts' load (`LoadSingleton`) or the reset above.

A plain death is different. When the player dies without a Retry, the
engine resets nothing. The scripts move the player to the sickbay, set
weapons to Pistol, Grenade and C4, and revive at full health. Traced in
the scripts (`death.rs`). In the engine, death only posts the
object-death event.

## Her death watch (changed 2026-12-24, not yet play-checked)

`MrxPlayer.OnPlayerJoined` sets the `ObjectDeath` watch that runs
`PlayerDied` (from the script, 8d35cf13). The 360 calls it as she joins
(0x8220EC98, 0x82466F28, 0x82467230). The port had that call behind
`--script-join`, so in play her death reached no script: no contract
cancel, fanfare or sickbay, and the 30 s fallback stood her up (native
Linux play, PmcCon001, `--load-slot 0`; its mission log has the scripts
registering the callback and no call of it). The alpha now makes the call
unless `--no-script-join`. Checked with synthetic scripts only
(`mission.rs` tests), not with the game's.

- While a contract's fanfare waits for her answer the fallback stands
  still (**Invented**). Without the game's HUD, Enter answers a failed
  one Continue (**Invented**).
- While she is dead the scripts' `Object.SetHealth` doesn't heal her and
  she takes no pickup (**Invented**: the health native, 0x8232E6A8, only
  writes the health; what it does for a dead object, and what stops her
  pickups, are not traced).
- A load, the retry included, stands her up with full health before the
  scripts' data is applied (**Inferred**: play goes on with her alive; no
  traced reset step writes her health).

## Port checklist

1. Keep the regen in the scripts. Mark the alpha's 4 s and 25 a second
   fallback as Invented, as it is. No engine regen exists. Better: make
   the fallback the script's own rule (7.5 s delay; 3% of the missing
   health a tick, at least 1, twice in a seat; next tick after
   max(2.5 / amount, 0.3) s). Measure: from 10 health, 90 missing, the
   first tick 7.5 s after the hit adds 2.7.
2. Do not scale damage by difficulty: the 360 game never reads it.
3. A player riding a vehicle takes no direct damage unless her bit
   0x40000 (component 0x83653E8C) is set.
4. Port the load reset in order, as listed above. A retry load now
   sends `Command::LoadReset` ahead of the scripts' load, and
   `Game::reset_for_load` gives up the pursuit, zeroes the camera's
   modifiers, puts her out of her seat and survival mode, and drops the
   rounds in flight and the running effects. Still to do, of the list:
   - pursuit defaults beyond giving it up (the level times, m2-game's);
   - the debris manager's hidden list (0x8220A6E8): the alpha hides
     no dead objects that way. The wrecks' chunks go (the debris
     manager's pieces, `Debris_Activate` 0x82209B40, pools emptied by
     0x8220A838). The scripts' spawns go
     (`ScriptWorld::remove_transients`), and so do the road traffic
     (0x82265810, `RoadTraffic::remove_for_load`) and the passers-by
     (0x8226C3C4, `People::remove_walkers`).
5. In co-op (parked):
   - the 60 s `CoopRevive` hint;
   - the revive and teleport events to `MrxPlayer`;
   - spawn points of kind 3, with a 15 s hold.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82396088 | `PlayerSlots_StepAll` | Each frame, every player slot |
| 0x82439D88 | `PlayerSlot_Step` | Revive hint timer, placement, survival |
| 0x82439930 | `PlayerSlot_PlaceStep` | Spawn point placement, 15 s hold |
| 0x824393F8 | `PlayerSlot_IsInGameState` | In one of four in-game states |
| 0x8249D190 | `Net_OnRevivePlayer` | `RequestPlayerRevive` to the scripts |
| 0x8249D350 | `Net_OnTeleportPlayer` | `TeleportHeroesToLocations` to the scripts |
| 0x8249D630 | `Net_OnPlayerPlaced` | Picks one of the two above |
| 0x822F8868 | `AI_ResetForLoad` | AI agents reset |
| 0x82211670 | `World_RemoveTransients` | Temporary objects removed |
| 0x824BB868 | `Camera_ResetModifiers` | Camera modifiers zeroed |
| 0x822975E0 | `World_ClearRemovalList` | Listed objects removed |
| 0x823A67B0 | `CompTable_Health` | `Health` table |
| 0x823C1DA8 | `CompTable_RuntimeHealth` | `RuntimeHealth` table |
| 0x823F41F0 | `Schema_Health` | `Health` fields |

## Still open

- `Player.GetRetryPosition` (0x8233F3D8) is not in the port. No shipped
  script calls it ([lua-natives.md](lua-natives.md)).
- What 0x821F0558 resets: vector code.
- The other three in-game states in 0x824393F8.
