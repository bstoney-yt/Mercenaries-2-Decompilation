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
- **The trespass detector.** Each frame the engine works out which
  faction zones each player stands in and calls the faction manager's
  `TresspasserCallback` on every change. Ported 2026-12-28, not yet played
  ([gaps/trespass-detector.md](gaps/trespass-detector.md)). The same mask
  also marks trespassers in the soldiers' percepts, which is not ported.
  Traced.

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
| +0x10 bit 0 | Changed since the last save | set by `AddCash`, `AddFuel` and `SetFuel` when they change something, not by `SetCash` (corrected 2026-12-28; it was written as set by any change) |

- `AddCash` takes away at most what there is: cash never goes below 0.
- `AddFuel` adds with no limit; the scripts keep fuel within capacity.
- Amounts are cut toward zero to a 32-bit whole number (`ScriptArg_Int`
  0x82308320). Without a number the answer is nil and nothing changes.
- `SetCash` and `SetFuel` take an optional second argument. When it is
  true, they change nothing. No shipped script passes it. Inferred: a
  network hook.

The port does the same since 2026-12-28 (`money.rs`), but for the
changed bit ([gaps/money-and-tostring.md](gaps/money-and-tostring.md)).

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

### Faction zones and trespassing (Traced; the callback ported)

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
   The calls are queued, and made at the start of the frame's script step,
   the last queued first (0x82309378, 0x8230A4C0).
3. It keeps the new mask.

Height plays no part: a player flying over a zone is in it.

The soldiers use the same mask. `Percept_UpdateTrespass` (0x822D5AB8)
works on a percept of a player, or of a vehicle with a player in it,
that belongs to another faction than the perceiver. When
`FactionZone_PlayerInFactionZone` (0x822FB160) finds that player in a
zone of the perceiver's faction, the percept's bit 0x400000 at +0xE8 is
set; otherwise it is cleared. `PerceptHandler_Targets` asks the same
question. While it is set, 0x822CED18 gives the mind's feeling as -38 or lower,
unless the player is disguised: then it gives the relation to the vehicle.
0x822E0D68 keeps a trespasser as target
([gaps/provoked-faction-and-disguise.md](gaps/provoked-faction-and-disguise.md)).
Other readers take the mind's own feeling (+0xE4) themselves and hold it at
-38, or compare it as if it were, without asking about the disguise there:
0x822E0D68 again (on the way to the goal 0x23), 0x822DAFD0,
`PerceptHandler_VehicleEntry` (0x822DE380), `PerceptHandler_Events`
(0x822DE528), `AiPercept_RecordInfraction` (0x822DEFC0, twice) and 0x822DB8C0
(which asks about the disguise after, for a feeling the bit did not lower).
All recovered code. There may be more: these are the ones a search of the
recovered code for a test of this bit found.
Whether the `Trespassing` infraction, kind 4 in
[reporters.md](reporters.md), comes from it is open.

What the scripts do with the callback (From samples):
`MrxFactionManager.HandleTressPasser`, on entering, plays one of the
faction's `tTresspassVO` lines (Fiona; a generic pair when the faction
has none) at contract priority. It then plays no other trespass line for
60 s. Leaving plays nothing. But leaving more than 60 s after the last line
sets the same "line played" flag with no timer to clear it, so no trespass
line plays again until the module is loaded anew (corrected 2026-12-28; it
was written as "leaving does nothing").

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
  infractions: damage person 3, kill person 50, damage object 1,
  destroy object 25, trespassing 20, hijack 10, and special events by
  their own amount. The loss has no cap. The total is only floored at
  -60, so special events with negative amounts can win back at most 60
  (corrected in round 72; it was written as "at most 60" before). The faction's next report then waits twice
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

## Rounds 72 to 74: mood over time, what blows a disguise, fuel and money

### Faction mood (round 72; From samples, the engine side Traced)

- **No decay.** Nothing moves a relation on a timer. Only these write
  it: the faction manager's setup (each faction 100 with itself, then
  the starting values above), a finished report, a bribe, contract
  rewards (`ChangeRelation` by the reward's mood), story beats
  (`ChangeRelation` by -200 in two contracts, which pins a faction to
  Hostile), and scripted attitude events. So a faction you hurt stays
  angry until you pay, bribe or do work for it. The engine's
  `Relation_Set` only clamps to -100..100 (Traced, above).
- **Thresholds** are as in the table above: Hostile below -33, Friendly
  from 33. Crossing a band posts `Attitude` with the old and new band.
- **Reports** dock the weighted total with no upper limit. One report
  that saw two kills costs 100 at once. When a report leaves the
  relation at -100, the faction's pursuit goes up a level.
- **Bribes** cost floor(20% of the cash you hold) and set the relation
  straight to 66.5 (the middle of Friendly), whatever it was. Only
  factions whose mood can move and that are below Friendly are offered.

### What blows a vehicle disguise (round 73; Traced)

There is **no disguise on foot.** `Object.IsDisguised` (0x823309B0)
answers only from the vehicle disguise block (player flag 0x40, with
disguises switched on).

The gauge itself is as `vehicle_disguise.rs` has it: it starts at 0 when
she gets into a vehicle with a `VehicleDisguiseScale`, fills to 100 over
`GainTime` (10 s by default) while nobody close sees her, and she is
disguised at 100. A watcher within `InvestigationDistance` (30 m)
drains it over `LoseTime` (40 s).

`VehDisguise_Drop` (0x824457F8) blows it at once. It sets the gauge to
0, stops the filling, holds any refill off for 2 s, and clears the
disguise. If she was disguised, or was filling it with no watcher under
30, every mind looks at her afresh (`AiMgr_ResetSenseOfPlayer`). Its
callers are the full list of what gives her away:

| Cause | Where | Notes |
|---|---|---|
| Getting out, or a vehicle without disguise data | `VehDisguise_OnEnterExit` 0x82446568, `VehDisguise_UpdateCover` 0x824463F0 | |
| Someone who is not a player rides in it | `VehDisguise_HasAiRider` 0x82446330 | any rider without a player record |
| Pressing the button with input bit 0x100 while driving | player character update 0x8242E7A0 (call at 0x8242F010) | It starts the vehicle's sound event 0xFC703E23 first. That hash is `name_hash("honk")` (checked in round 75), and `spawn_sound.rs` already has this update starting it as the horn goes down. So it is the horn. One press blows it outright |
| The vehicle deals a hit of 1.0 damage or more to a character (a run-over, for example; the damage message's source +0x18 is the vehicle) | `AnimDriver_OnDamage` 0x824203F0 (a character's damage handler) -> `VehDisguise_DropRidersOnHit` 0x82445938 | source of kind car, tank, helicopter, boat or physics kind 8 (kinds 2/3/4/8/10); every rider |
| A shot fired from the vehicle | `AiMgr_ReadGunshots` 0x822FA410 (event 0x2C49ADC9 from `Gun_ShotLoop`) | the shooter, or its owner, is looked up in store 0x83656058 and its driver loses the disguise. Inferred: that store is the vehicle's |
| A player's gunshot heard by a soldier | `PerceptHandler_Sounds` 0x822DF5C0 | already in [ai-minds.md](ai-minds.md): players riding with the shooter |

Running someone over is the hit row above: the run-over person's
damage handler sees the vehicle as the source of a hit of 1.0 or more
(corrected in round 83; the earlier reading had the vehicle taking the
hit). Getting close is not on the list either: it only drains the gauge
over 40 s.

`AiMgr_ReadGunshots` also feeds hearing. Every mind hears a shot with
strength 30 / (d + 30), d being the distance from 0x822EBDB8.
Strengths of 0.2 or less count as 0. Each shooter's threat is added up
per mind in two slots, capped at 20.

`VehDisguise_PerceivedFaction` (0x82445778) is what
`Player.GetVehicleDisguiseState` returns second: the vehicle's root
faction while she is disguised, else her own (`Faction_Root`
0x82251E68 walks the parent links to the top).

### Fuel and money (round 74; Traced for pickups, From samples for support)

**Spending.** A support call is allowed only when fuel is at least the
item's `nFuelCost`, unless the item is `bUnrestrictedByFuel`
(`MrxSupportManager`). When the sequence starts (`MrxSupport`
`BeginSupportSequence`):

- it takes min(cost, fuel held) of fuel;
- for an item with a free-use count (`GetFreebieQty` answers a number,
  0 included), it uses up one free use when at least one is held, else
  it takes the cash cost;
- for an item with no free-use count, it takes one from the stockpile
  if there is one, and no cash.

`RefundCosts` gives back the fuel, the stockpile item and the freebie,
but not the cash. Only the helicopter delivery calls it, when its
landing order fails.

Airstrike prices (`MrxSupportData`):

| Strike | Cash | Fuel |
|---|---|---|
| Artillery | 150,000 | 140 |
| Bombing run | 75,000 | 140 |
| Bunker buster | 200,000 | 300 |
| Carpet bomb | 250,000 | 280 |
| Cluster bomb | 75,000 | 220 |
| Combat air patrol | 150,000 | 280 |
| Cruise missile | 400,000 | 160 |
| Daisy cutter | 250,000 | 300 |

The other strikes fill their entries from shared values and are not
listed here.

**Refills.**

- **Pickups walked over** (`Pickup_WalkOver` 0x8228F5E8). Records of
  `Type` 5 call `MrxPmc.AddCashQty(amount, nil, "[Generic.Pickups]")`
  and records of `Type` 6 call `MrxPmc.AddFuelQty(amount)`. The amount
  is the record's `AmmoValue`. Both are always taken, with the pickup
  effect, and the pickup is removed. `AddFuelQty` caps at the capacity.
  A pickup with an equipment record (`Type` 2) is not walked over at all.
- **Munitions crates** (`MrxMunitionsPickup`). A crate's stock number
  picks its contents: 1 to 17 are support strikes (one into the
  stockpile), 18 gives 50 fuel, 19 gives 500, 20 gives 5,000, and 21
  gives 100,000 cash. Crates get a blip within 175 m. The first fuel
  crate plays Fiona's line once.
- **Contract rewards** add fuel by tier (table above). Fuel tanks at the
  base raise the capacity, not the fuel.

### Port checklist (rounds 72 to 74)

1. **Report penalty:** no cap on the loss. Fix the "at most 60" note in
   `m2-game` `report.rs` (the scripts already do the maths, so play is
   right; only the comment is wrong).
2. **Vehicle disguise:** the playing build (`m2-alpha` `disguise.rs`)
   uses an invented model. It starts full, a honk costs 30, it leaks 12
   a second within 12 m and comes back at 5 a second. Replace it with
   `m2-engine` `vehicle_disguise.rs`, which is the traced model. Then:
   - one horn press (confirmed, round 75), a shot from the vehicle, or a hit of 1.0 or more
     it deals to a character (a run-over) blows it to 0 with a 2 s hold before refilling;
   - an AI rider blows it;
   - after a blow it fills again from 0 over `GainTime` once nobody is
     close.
   Measure: the HUD gauge reads 0 one frame after a horn press, and
   reaches 100 after 10 s with nobody within 30 m.
3. **Support fuel:** nothing to port. The scripts charge and refund as
   above. Check that a call with too little fuel is refused with the
   fuel denial message.
4. **Pickups:** `Type` 5 and 6 go through the scripts' `AddCashQty` and
   `AddFuelQty` (stats reason `[Generic.Pickups]`), so the capacity cap
   and the HUD follow.

## Port checklist

1. **Trespass detector** (ported 2026-12-28, `trespass.rs`):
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
   faction. The readers found so far are given above; not ported.
3. **Cash and fuel natives** (ported 2026-12-28, `money.rs`): whole
   numbers, and `SetCash`/`SetFuel` do nothing when the second argument
   is true. Still missing: the save-dirty flag.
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
| 0x824457F8 | `VehDisguise_Drop` | Blow the disguise |
| 0x82445778 | `VehDisguise_PerceivedFaction` | Faction she passes for |
| 0x82445938 | `VehDisguise_DropRidersOnHit` | A hit of 1.0 or more dealt by the vehicle blows its riders' disguises |
| 0x82446568 | `VehDisguise_OnEnterExit` | Getting in or out |
| 0x82446330 | `VehDisguise_HasAiRider` | A rider who is not a player |
| 0x822FA410 | `AiMgr_ReadGunshots` | Shots heard; a shot from a vehicle blows its driver's disguise |
| 0x824203F0 | `AnimDriver_OnDamage` | Damage message on a vehicle |
| 0x82251E68 | `Faction_Root` | Top of a faction's parent links |
| 0x82467B70 | `Player_FromCharacter` | Player record of a character |
| 0x8228F5E8 | `Pickup_WalkOver` | Walked-over pickups, cash and fuel to the scripts |
| 0x823309B0 | `lua_Object_IsDisguised` | Vehicle disguise flag only |
| 0x8242E7A0 | player character update | Horn press blows the disguise |

## Still open

- Whether the percept trespass bit (0x400000 at +0xE8) has readers beside those
  named above, and what follows from it in each.
- What the network path of `SetCash`/`SetFuel`'s second argument is for.
- The starter data's `bBribeSystem` values per chapter (`WifStarterData`).
