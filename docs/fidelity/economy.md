# Faction mood and the economy: who does what

This page maps faction mood (standing, hostility, bribes, trespassing) and
the economy (cash, fuel, the shop, rewards, supply drops). For each part
it says what the 360 engine does, what the shipped scripts do, and what
the port still lacks. It builds on [factions.md](factions.md) (standing,
pursuits, skirmishes, support), [reporters.md](reporters.md) (witnesses
reporting the player), [progression.md](progression.md) (the shop as
script code) and [lua-natives.md](lua-natives.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output or script code is
reproduced. Evidence labels are from [README.md](README.md):
**Traced** is recovered code in the 360 program. **From samples** is read
from the compiled scripts in `vz.wad`, which the port runs as they are.
Names in `code font` are the names now given to these functions in the
project's Ghidra database (2026-12-02, tag `economy-2026-12-02`).

## Summary

- **Mood and money are script code.** Eighteen script modules carry it
  (`MrxFactionManager`, `MrxPmc`, `MrxShop`, `MrxBriefing`,
  `MrxRewardData`, the `MrxSupport*` family, the faction gauge, the PMC
  garage and the `FactionZone` object script). They call **121 distinct
  natives, and the port answers all 121** (measured against the audit
  table of [lua-natives.md](lua-natives.md)). So the port already runs
  the rules below as the game does, as long as the engine side feeds the
  scripts the same events.
- **The engine side is small.** It is the relation store, the cash and
  fuel counters, the reporter system, the vehicle disguise and one
  trespass detector. All are in the port.
- **The trespass detector** (ported 2026-12-02, `ported_init.rs`): each
  frame the engine works out which faction zones each player stands in
  and calls the faction manager's `TresspasserCallback` on every change,
  which plays Fiona's "you're in their zone" lines. The same mask also
  marks trespassers in the soldiers' percepts, which the port does not
  do yet. Traced.

## Engine services

### Relations (Traced; ported)

One value per ordered pair of factions, -100 to 100, in a link table
(0x83653928). `Relation_Set` (0x822F0600) clamps to -100..100 (constants
0x820F8C3C, 0x820D9F18), stores, empties the read caches
(`Relation_ClearCaches` 0x822F0718) and sets bit 0x40 of +0x17DD on every
mind, so they all look at their targets again. In a network game it also
sends the new value. `Relation_Get` (0x822F0440) reads through a cache.
On a miss, `Relation_FindRecord` (0x822F02C0) walks each side up its
parent link (0x836539A4) until a record is found. With none, the answer
is 100 when both sides reach the same faction, else 0.

The port's `Ai.SetRelation` and `Ai.GetRelation` (`api.rs`) already do
this. A network client takes a 9 x 9 table from the host instead
(`Net_ApplyCachedFactionRelations` 0x824A0598, table 0x82FB1238) and then
calls the scripts' `NetInitializeClientFactionRelations`. Networking is
parked.

### Cash and fuel (Traced; ported)

Both live in the profile record (pointer 0x83134474), as whole numbers:

| Field | What | Natives |
|---|---|---|
| +0x2C | Cash | `GetCash` 0x8233F588, `SetCash` 0x8233F5C0, `AddCash` 0x8233F668 |
| +0x30 | Fuel | `GetFuel` 0x8233F728, `SetFuel` 0x8233F760, `AddFuel` 0x8233F828 |
| +0x2CC | Fuel capacity | `GetFuelCapacity` 0x8233F8D0, `SetFuelCapacity` 0x8233F908 |
| +0x10 bit 0 | Changed since the last save | set by `SetFuel` when the fuel changes; `SetCash` does not set it |

- `AddCash` takes away at most what there is: cash never goes below 0.
- `AddFuel` adds with no limit; the scripts keep fuel within capacity.
- `SetCash`, `SetFuel`, `AddCash` and `AddFuel` read their amount as a
  whole number (`0x82308320`: truncated toward zero).
- `SetCash` and `SetFuel` take an optional second argument. When it is
  the boolean true (`0x82308230`; any other type reads as false), they
  change nothing. No shipped script passes it. Inferred: a network hook.

The port does the same (`api.rs`, 2026-12-02): cash and fuel only ever
hold whole numbers. It has no save-dirty flag to set.

### Reporting (Traced; ported)

Witnesses tally infractions and one per faction reports the player
([reporters.md](reporters.md)). The faction manager turns a finished
report into a relation change (below). The port has it (`report.rs`).

### Vehicle disguise (Traced; ported)

The disguise meter, its watchers (at most 8, each kept 3 s) and the
scripts' `InvestigatorCallback` are in `m2-engine` `vehicle_disguise.rs`.
The functions now have names: `VehDisguise_Tick` 0x82445C38,
`VehDisguise_AddWatcher` 0x82445EC8, `VehDisguise_RemoveWatcher`
0x82446008, `VehDisguise_TickWatchers` 0x824460F8,
`VehDisguise_NotifyWatcher` 0x82446790, `VehDisguise_NotifyState`
0x824466A8, `VehDisguise_UpdateCover` 0x824463F0,
`AiMgr_ResetSenseOfPlayer` 0x822F87C0 and `AiMgr_ForgetWatcher`
0x822F8A10.

### Faction zones and trespassing (Traced; ported)

A `FactionZone` entity (component table 0x83653BCC, record: its
faction's guid) has a volume. When it wakes, `FactionZone_OnActivate`
(0x82400940) does two things:

- It gives the zone's faction a bit (table 0x8364C5A8, count 0x8364C5E8,
  at most 32 factions). All zones of one faction share the bit.
- It adds a row to the runtime zone list (`RtFactionZone`, 0x83658568):
  the volume's box (minimum x and z, maximum x and z, from the volume's
  +0x3C, +0x40, +0x34, +0x38), the faction, its bit and the volume.

`FactionZone_OnDeactivate` (0x82400A98) takes the row out again.

Each frame, `Player_RideSnapshot` (0x822F7B30) records each of the two
local players for the AI. Among other things it does this:

1. It works out the player's zone mask (`FactionZone_MaskAt` 0x822F0778).
   For every row whose box holds the player's x and z, the volume's
   polygon is tested (`Volume_ContainsXZ` 0x821AEE90: even-odd crossings
   in x-z). Each hit sets its faction's bit.
2. It compares the mask with last frame's. For every bit that changed,
   when a callback is set (0x83134298, from `FactionZone.Init`), it calls
   `callback(player character, entered, faction guid)`.
3. It keeps the new mask.

Height plays no part: a player flying over a zone is in it.

The soldiers use the same mask. `Percept_UpdateTrespass` (0x822D5AB8)
works on a percept of a player, or of a vehicle with a player in it,
that belongs to another faction than the perceiver. When
`FactionZone_PlayerInFactionZone` (0x822FB160) finds that player in a
zone of the perceiver's faction, the percept's bit 0x400000 at +0xE8 is
set; otherwise it is cleared. `PerceptHandler_Targets` asks the same
question. Open: which code reads the bit (likely the `Trespassing`
infraction, kind 4 in [reporters.md](reporters.md)).

What the scripts do with the callback (From samples):
`MrxFactionManager.HandleTressPasser`, on entering, plays one of the
faction's `tTresspassVO` lines (Fiona; a generic pair when the faction
has none) at contract priority. It then plays no other trespass line for
60 s. Leaving does nothing.

The port (`ported_init.rs`, `zone_mask` and `update_trespass`, run
each frame from `Mission::tick`) takes every placed `FactionZone` entity
with its `LineRegion` outline as a row, gives each faction a bit the
first time one of its zones is seen, tests the player's x and z (her
vehicle's when she rides) against each outline (even-odd) and calls the
callback with (her, entered, the faction's guid) for each changed bit,
lowest first. Each crossing is logged as `trespass: entered faction zone
<guid>, callback called` (or `left`, or `(no callback set)`). Inferred: zones get their bits in guid order, where
the 360 gives them in the order they wake; the bit order only decides
which of two crossings in one frame is told first. Not ported: the
percept bit below, and the second local player.

The `FactionZone` object script (0x67267CC1) is separate. It uses
boundary events to tell the HUD (`TrespassStateChange`), and the port
runs it already.

## Script rules (From samples)

The port runs these scripts unchanged. The values are listed so port
work and playtests can check them.

### Attitudes and standing (`MrxFactionManager`)

- **Three attitudes** by relation to the PMC:

  | Attitude | Relation | Price scale | Colour |
  |---|---|---|---|
  | Hostile | -100 up to, not including, -33 | none (no sale) | 255, 0, 0 |
  | Neutral | -33 up to, not including, 33 | 1.5 | 200, 200, 200 |
  | Friendly | 33 to 100 | 1 | 0, 127, 255 |

  An attitude's median is the middle of its range: Hostile -66.5,
  Neutral 0, Friendly 66.5.
- **The HUD meter** shows a relation of -100..100 as 0..100.
- **Factions.** Allied, China, Guerilla, OC and Pirate are the "dynamic"
  ones the player can move. Civilian, PMC and VZ are fixed.
- **Starting standing.** At setup every faction is set to 100 with
  itself. Each dynamic faction's starting value comes from a function:
  - Guerilla and OC start at the Friendly median;
  - Pirate starts at the Neutral median;
  - Allied copies OC's standing and China copies the Guerilla's.
- **Changes.** `SetRelation` refuses a faction whose attitude is locked
  ("not mutable"), except the PMC's own row. It writes the engine
  relation and updates the HUD gauge and the PDA. It posts `Attitude`
  when the attitude band changes. At 100 it grants the faction's
  achievement (`ACHIEVEMENT_STAND_UP_AND_SHOUT`, `LONGING_FOR_FIRE`,
  `FOREVER_FREE`, `DIRTY_DEEDS`, `ISLAND_DOMINATION`).
  `ChangeRelation` adds to the current value.
- **Reports.** A finished report docks standing by the weighted
  infractions, at most 60: damage person 3, kill person 50, damage
  object 1, destroy object 25, trespassing 20, hijack 10, and special
  events by their own amount. The faction's next report then waits twice
  its `nReportFrequency` (15 s, VZ 20 s), else 30 s. At -100 a report
  raises the pursuit one level instead of a Fiona line. This is already
  in `report.rs`.
- **Pursuit.** `IncrementPursuit` raises the faction's level by one, to
  at most 3. It sets 5 s on the clock and shows the HUD's pursuit for
  5 s. Level times are set to 120 s and 300 s at setup
  (`Pg.SetPursuitLevelTimes`).
- **Collateral damage.** A civilian human killed by a player charges a
  penalty in cash. It starts at -5,000. Every 20th casualty restarts the
  count and doubles the penalty, down to -1,000,000. It also posts
  `CollateralDamage` and a tutorial, and lines play on the 1st, 5th, 10th
  and 15th, else 40% of the time. The port has it (`m2-alpha`
  `mission.rs`, `ResolveCivCasualty`).
- **Flybys.** Random flybys of support planes, by chapter, with
  altitude, speed and template per entry (`tFlybys`).

### Bribes (`MrxBriefing`)

Offered in a briefing when the starter data turns the bribe system on
(`bBribeSystem`). The list is every faction whose attitude can change
and is below Friendly (`GetBribableFactions`). A bribe costs the floor
of 20% of the PMC's cash at that moment. Paying sets the faction's
relation with the PMC to the Friendly median (66.5) and books the cash
under `[Generic.Bribes]` in the stats.

### Cash and fuel (`MrxPmc`)

- `AddCashQty` keeps cash within 0..1,000,000,000. It updates the HUD,
  posts `CashAdded` and books credits and debits by reason for the
  stats screen.
- `AddFuelQty` keeps fuel within 0..capacity. The `NoFuel` tutorial
  starts at 0; the `LowFuel` tutorial starts at 10% of capacity or less.
- Capacity may be set between 300 and 9,999. Each fuel tank bought for
  the PMC base adds its `nFuelCapacity`. The tank is spawned at the base
  (`_pmcoutpost_bld_fueldepot`, `PMC Fuel Tank <n>`), and its capacity is
  taken away again when it is destroyed.

### The shop (`MrxShop`)

A purchase costs the item's cash cost x the vendor's price scale x the
quantity. The price scale is the vendor faction's attitude to the PMC
(table above), or 1 for a custom vehicle shop. A locked item cannot be
bought. Support items go into the stockpile and equipment is unlocked;
both are paid with `AddCashQty` under `[Generic.ShopItems]`.

### Contract rewards (`MrxRewardData`)

Rewards come in tiers, as cash, fuel and mood:

| Tier | Cash | Fuel | Mood |
|---|---|---|---|
| chapter one tiny | 5,000 | 5 | 5 |
| chapter one small | 100,000 | 100 | 25 |
| chapter one medium | 300,000 | 250 | 50 |
| chapter one large | 500,000 | 500 | 75 |
| chapter one boss | 750,000 | 1,000 | 100 |
| chapter two tiny | 50,000 | 10 | 5 |
| chapter two small | 500,000 | 200 | 25 |
| chapter two medium | 1,000,000 | 500 | 50 |
| chapter two large | 2,000,000 | 1,000 | 75 |
| chapter two boss | 2,000,000 | 2,500 | 100 |

Granting a reward pays the cash (an override when set; halved when the
halving flag is on), adds the fuel and applies each faction's mood
change through `ChangeRelation`. It also adds support items, unlocks
equipment and fills the stockpile, with a fanfare.

### Supply drops and support

The catalogue, its cash and fuel prices and the call-in sequence are in
[factions.md](factions.md#support-and-strikes) and `support.rs`. The
deliveries are script modules over natives the port answers:
`MrxSupportDelivery` (a helicopter carries the load on its winch and
drops it), `MrxSupportCopterDelivery`, `MrxSupportPickup`,
`MrxSupportTransit` and `MrxBoatDelivery`.

## Port checklist

1. **Trespass detector** (done 2026-12-02, but for the second player):
   - keep the `FactionZone` volumes awake as rows (box and polygon) with
     one bit per faction;
   - each frame, for each local player, compute the mask with
     `Volume_ContainsXZ` (x-z only);
   - on each changed bit, call the stored `TresspasserCallback` with
     (character, entered, faction guid).

   Measure: entering a VZ zone plays one of `Fiona.FactionZone.*` and no
   second line within 60 s.
2. **Trespass percept bit** (`Percept_UpdateTrespass`): set it for a
   target of another faction standing in a zone of the perceiver's
   faction. Wait for the reader (Open) before using it.
3. **Cash and fuel natives** (done 2026-12-02): whole numbers, and
   `SetCash`/`SetFuel` do nothing when the second argument is true. The
   port has no save-dirty flag to keep.
4. **Nothing to port in the scripts**: the attitude bands, bribes, shop
   prices, rewards, collateral damage and fuel limits run as they are.
   Check them in playtests against the tables above.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x822F0440 | `Relation_Get` | A pair's relation, through the cache |
| 0x822F0600 | `Relation_Set` | Clamp, store, minds look again |
| 0x822F02C0 | `Relation_FindRecord` | The record, walking parents |
| 0x822F0718 | `Relation_ClearCaches` | Empty the caches |
| 0x824A0598 | `Net_ApplyCachedFactionRelations` | Client: the host's table |
| 0x822F0778 | `FactionZone_MaskAt` | Factions whose zones hold a point |
| 0x82400940 | `FactionZone_OnActivate` | Bit and row for a zone |
| 0x82400A98 | `FactionZone_OnDeactivate` | Row out |
| 0x822FB160 | `FactionZone_PlayerInFactionZone` | Player in a faction's zone |
| 0x822D5AB8 | `Percept_UpdateTrespass` | Percept trespass bit |
| 0x821AEE90 | `Volume_ContainsXZ` | Point in a volume |
| 0x82446790 | `VehDisguise_NotifyWatcher` | `InvestigatorCallback` |
| 0x82445EC8 | `VehDisguise_AddWatcher` | A watcher on |
| 0x82446008 | `VehDisguise_RemoveWatcher` | A watcher off |
| 0x824460F8 | `VehDisguise_TickWatchers` | Watchers run down |
| 0x82445C38 | `VehDisguise_Tick` | One player's tick |
| 0x824466A8 | `VehDisguise_NotifyState` | State callback |
| 0x824463F0 | `VehDisguise_UpdateCover` | Cover in a disguise vehicle |
| 0x822F87C0 | `AiMgr_ResetSenseOfPlayer` | Minds forget her |
| 0x822F8A10 | `AiMgr_ForgetWatcher` | An AI off both lists |

## Still open

- Who reads the percept trespass bit (0x400000 at +0xE8).
- What the network path of `SetCash`/`SetFuel`'s second argument is for.
- The starter data's `bBribeSystem` values per chapter (`WifStarterData`).
