# Vehicles' guns with nobody at them fired at her

Functional bug, found from the bot night of 2026-12-28 (bf71552c), in which
PmcCon002 was lost with three deaths. Mapped notes it was compared with:
[death.md](../death.md), [damage.md](../damage.md),
[weapons.md](../weapons.md),
[soldier-fire-control.md](../soldier-fire-control.md) and
[vehicle-weapons.md](../vehicle-weapons.md).

## What killed the bot

| Contract, try | Where | What did it |
|---|---|---|
| PmcCon002, 1 (343 s) | swimming by the rig | 175 health by 44 rounds, the last ones 0x800056ad; 30 by a hand grenade |
| PmcCon002, 2 (600 s) | swimming under the rig | 109 by 30 rounds, the last ones 0x800056ad |
| PmcCon002, 3 (759 s) | swimming under the rig | rounds 0x800056ad: about 91 health in the last 11 s |
| OilCon052 | - | **No death in that night's log.** It was stopped as stuck, which [autoplay-stuck-oilcon052.md](../../autoplay-stuck-oilcon052.md) explains |

Only the logs of 2026-12-28 were at hand; the earlier nights are not checked.

Round 0x800056ad there is that of the side guns of the two patrol boats at
the rig (`Type 14310 (Driver)`, 0xf9805 and 0xf9806). The log gives each a
crew of one, the driver, and yet three or four of its guns going for her at
each look. The log does not name who fired a round: that these guns fired
the fatal ones is Inferred from the round, the place and those lines.

The bot's own part: it swam to and fro in the boats' reach, with 30 rounds
in all on the later tries because a Retry took her weapons
([retry-weapons.md](retry-weapons.md), fixed since). Whether it would have
lived without the empty guns is unknown.

## The difference, and the fix

| | What | Level and source |
|---|---|---|
| Original | A gun is worked by the mind of whoever sits at it. The fire control runs from a rider's own tasks and fires his current weapon; his weapons are those of the seat he sits in | Recovered code: 0x822C95D8 (called from 0x822A9750, 0x822ACB28, 0x822B6508, 0x822B7C10), 0x822EE6D8, 0x822EE5D0, 0x822EE8E8 |
| Original | A template's riders are made only for the seats its `Rider` records name | Recovered code: 0x82408C30 |
| Original | `Type 14310 (Driver)` (0x80008226) has one `Rider`, the driver; `Type 14310 (Full)` (0x80009537) has four, the gunners too | Recovered data: the 360 disc's template database. The contract's layer adds no rider |
| Ours, before | Every armed seat of a vehicle with anyone of an army in it fired | `Combat::crews_fire` |
| Ours, now | An armed seat with none of the vehicle's crew in it does not fire and has no foe | `manned`, `crates/m2-alpha/src/combat.rs` |

Those the scripts seat count too. From the 360 code, `Vehicle.Enter`
(0x82347558) moves one person into one seat and puts out, of the others, only who sits there
(0x822A03F8). Ours lost that for a vehicle not in play yet: a gunner's seat
was forgotten, and a driver took the place of the template's whole crew. With
the new rule their guns would have been silent. Now each waits for the vehicle
in their own seat and the rest of its crew stays (`Scene::boarded`,
`seat_boarded`). Whether a contract does this is not known.

- **A helicopter not in play yet:** its passengers and gunners are handled as
  before this change (they ride unseen). A driver put in one through
  `seat_aboard` is not: he joins the template's crew where he used to replace
  it, so the template's gunners stay. That follows the rule of 0x822A03F8.
- **Someone who changes seats** is put out of their own first (Recovered code:
  0x822A03F8 calls 0x822A1280 on the newcomer too). Ours left them in both, so
  that the gun they had left still fired. Now their old seat is emptied, of the
  same vehicle or another, in play or not (`left` of `Command::EnterVehicle`,
  `off_seat`).
- **Someone put out of their seat by another** has no part in it any more
  (Recovered code, the same functions). In ours the first of two drivers stays
  aboard, but the seat is the second's: the first getting out does not empty
  it, and the second getting out does (`Fleet::seat_taken`).
- **A seat left before the vehicle is in play** comes in empty; the template's
  own rider does not get it back. Inferred from 0x822A03F8, by which he was
  put out as the other got in.
- **Someone with no known seat** (the vehicle is full, or its seats are not
  known): only one put in as its driver counts as sitting in `seat_driver`
  (`ScriptWorld::seat_held`, used for getting in and out alike). Anyone else
  has no seat to empty. Inferred: the original has no such rider. When its
  search (0x8229C800 for a driver, 0x8229D218 for a passenger) finds no seat
  of the kind, `Vehicle.Enter` seats nobody (Recovered code).

It is not only the boats: of the 225 crewed and armed templates in the 360
database, 108 have an armed seat with no rider (many tanks' roof guns).
Those guns are silent now too. A vehicle all of whose guns are empty no
longer counts as having a foe, so it no longer leaves its path for one
(`crew_foes`). That follows from the rule and is Inferred: what the 360's
driver without a gun does on seeing her was not looked at.

## Each source of damage to her

Levels as in [the index](../README.md). "360 data" is the disc's template
database and damage table, read for this note.

| Source | Ours | Original, and its source | How sure |
|---|---|---|---|
| **Who fires a vehicle's guns** | every armed seat | only seats with a rider (above) | Recovered code and data. **Differed; fixed** |
| Heavy round 0x800056ad (boats' side guns, jeeps' .50) | damage: **not known**, it is read from the player's PC data and neither the code nor the log gives it; 0.40 of it reaches her | damage 15, 0.2 less a metre from 20 m, at least 12; her share 0.40: 6 to 4.8 health a hit. 360 data | Share: same. Damage: not compared. The log's tally (99 health by 21 rounds of all kinds, 4.7 a hit) neither proves nor rules out a difference |
| Its gun 0x80006eb4 | rate and reach from the PC data, not known here; bursts by its hint | 450 a minute, reach 75 m. 360 data; cycle 0x822F0098 | Cycle: Recovered code, ported. Numbers not compared |
| Soldiers' rifle rounds (key `Bullet`) | damage: not known, as above; 0.25 of it reaches her | share 0.25. `Assault Rifle (VZ)` 0x80006b64: damage 9, 0.15 less a metre from 15 m, at least 4.5: 2.25 to 1.1 health a hit. `Automatic Rifle` 0x80006b6a: damage 14, 0.25 less from 20 m, at least 7: 3.5 to 1.75. 360 data | Share: same. Damage not compared |
| Hand grenade 0x8000a5f0 | when this was written one blast, 200 over 12 m, at 0.20: 36.0 at 1.2 m, 31.4 at 2.6 m; now two for her, as the original's | two blasts: its own, 160 over 5 m at 0.20, and its fragments', 200 over 12 m at 0.25. 360 data; fall-off 0x82291640 | **Differed, ours was the milder; fixed since**: [grenade-two-blasts.md](grenade-two-blasts.md) |
| Boats' rocket blast 0x8000568c | did her nothing, blocked each time | 200 over 5 m, with 300 over 15 m linked. 360 data | Was joined into one in the same way, now two for her. Not a cause |
| Soldiers' rate of fire | the gun's own rate, in bursts and pauses by its hint and the distance | both rifles 450 a minute; 0x80006b64 bursts of 0.8 s with 10.8 s between far off, 0.8 s and 1.8 s close; 0x80006b6a 0.5 s and 6 s, 3 s and 0.5 s close. 360 data; the pause doubled out of her view, 0x822F0098 | Rule: Recovered code, ported (`FireCycle`). Our numbers come from the PC data and were not compared |
| Soldiers' reach | under 1.1 of the gun's `FireRange`, 80 m without a hint (`npc::reaches`) | the same rule (0x822C95D8); `FireRange` 70 m for 0x80006b64, 80 m for 0x80006b6a: 77 m and 88 m. 360 data | Rule: Recovered code, ported. Our numbers not compared |
| Accuracy of soldiers on foot | wandering aim point | the same (0x822BFD90, 0x822BFCA8, 0x822BFFC0) | Recovered code, ported |
| **Accuracy of vehicle gunners** | aim at the lead point exactly, strayed by the gun's cone alone | the same wandering aim point as a soldier (0x822CB030, 0x822BFD90) | Recovered code. **Differs: ours hits more.** Not fixed: see below |
| Flight of vehicle gunners' rounds | strike at once | fly, as any round does ([weapons.md](../weapons.md)) | Recovered code. **Differs.** Not fixed |
| Falls | from 4.0 m, not a cause | `FallDistanceDeath` 4.0 (0x82205F20) | Recovered code. She lost nothing to one |
| Drowning | not a cause | not looked at | She lost nothing to it |
| Vehicles running into her | about 2 health in OilCon052, none in PmcCon002 | not looked at | Not a cause |
| Her health | the hero template's; the log had 100 | Mattias 120, Chris 100. 360 data | Jennifer's record was not found by name: Unknown |
| Survival clamp | stops at 3, then a tenth of each hit until dead | the same (0x822889F8, script 51728909) | Recovered code and data |
| Healing | after 7.5 s (4 s in survival) 3% of what is missing a tick | the same (script 51728909); the engine heals nobody (0x822889F8) | Recovered data |

## Still different

- **Vehicle gunners do not miss as the original's do.** Their aim needs each
  rider's own accuracy record, which the port does not carry to the gun. It
  bears on every manned gun; AllCon050's deaths by the same round look like
  one (Inferred: the jeeps there have a gunner).
- **Linked blasts are joined into one for everyone but her**
  (`Blast::joined`, `crates/m2-engine/src/weapons.rs`): widest reach,
  hardest damage, the first one's key. She has taken each for itself since
  [grenade-two-blasts.md](grenade-two-blasts.md).
- **Pursuit** still counts armed seats, manned or not, when it decides how to
  drive (`rider_list`, `crates/m2-alpha/src/pursuers.rs`).
- **Which seat of a kind.** `Vehicle.Enter` takes the vehicle's first seat of
  the kind asked for, free or not, and puts out who sits there, unless that
  one ranks above the newcomer: then nobody is seated (Recovered code:
  0x82347558, 0x8229C800, 0x8229D218, 0x822A03F8). Ours takes the first free
  one (`Seats::sit_by_type`, `crates/m2-game/src/vehicle_seats.rs`), so the
  two differ when the first is taken. Not fixed: the rank is not ported, and
  every script that seats several people would be touched. With no seat of
  the kind, ours still lets them ride, in another free seat or unseen.
- **Two script calls leave the crew as it was**, so a gun can still count as
  manned after them: `Vehicle.TransferToSeat`, and `Vehicle.Exit` for a rider
  the vehicle came with, whom the scripts never seated. In the original both
  leave the old seat empty (Recovered code: 0x822A6FF0, 0x822A7198;
  0x822A1280). Not fixed. Whether a contract does the second with a gunner is
  not known; the first is called by one script, 51728909.

## Checks

- `a_vehicles_gun_with_nobody_at_it_does_not_fire`
  (`crates/m2-alpha/src/combat.rs`), with made-up vehicles.
- `those_seated_before_a_vehicle_is_in_play_join_its_crew`
  (`crates/m2-alpha/src/mission.rs`), with a made-up boat.
- `a_driver_joins_the_crew_of_a_helicopter_to_come` and
  `a_rider_without_a_seat_leaves_the_waiting_driver_his` (the same file).
- `one_who_changes_seats_is_not_left_in_the_old_one`,
  `a_crews_own_rider_changes_seats` and
  `a_driver_put_out_of_his_seat_does_not_take_it_with_him` (the same file).
- `--crew-gun-check` with the player's own data: the boat with a driver
  alone, the boat with its whole crew and a gun jeep. No empty gun may fire;
  the first must have an empty gun and its driver must fire, and a gunner of
  each of the last two must. No game data for it was at hand
  here, so it has not been run.
- **Play check, still needed:** PmcCon002, by the patrol boats at the rig.
  Expected: rockets from a boat's driver, no machine-gun fire from its empty
  sides; a jeep with a gunner elsewhere still shoots. Send the log: its
  `hurt: a round ... by the crew of ...` lines name who fired.
