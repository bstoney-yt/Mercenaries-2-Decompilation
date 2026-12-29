# The vehicle count only climbs in a contract (bot alarm `vehicle-climb`)

Added 2026-12-28. Class: Functional bug (the port's own bookkeeping).
Priority: P2. Fixed in part, not play-checked. Related notes:
[population-density.md](../population-density.md) ("Where they go"),
[hibernation.md](../hibernation.md), [memory-growth.md](memory-growth.md).

**Most of the climb was no vehicles.** The scene's list keeps a slot for each
vehicle that ever loaded, and the bot's `pace:` line counted the slots. A
vehicle taken away left an empty slot that no other took, and mostly kept its
model's buffers.

## PmcCon001, night of 2026-12-27

16 at 47 s, 101 at 1080 s, 103 at the end. By the log's own lines, at the end:

| Kind | Slots | Vehicles left |
|---|---|---|
| The contract's and other layers', taken away as they went (two Retries: 33 and 37) | 70 | 0 |
| Pursuit's cars: each came under a new entity and so took a new slot | 9 | not logged one by one; 6 left their slot by the leash, others as wrecks |
| Road traffic: a slot an entity, used again | 6 | at most 2 wanted then |
| The rest: vehicles of layers that are in | 18 | nearly all |

Bodies in the world: 14 at the first minute, 18 at the end, 31 at most. The
two jumps, 36 to 55 and 79 to 101, are the Retries: the layers' vehicles came
again beside the empty slots of the last try.

Other logs, last line (`layer` = taken away with a layer):

| Log | Count | Placed | `layer` | Of the rest without a body |
|---|---|---|---|---|
| 12-27 OilCon001 | 139 | 45 | 61 | 13 vehicles the scripts spawned in all, 8 road slots |
| 12-27 OilCon002 | 111 | 73 | 21 | 6 road slots |
| 12-28 OilCon052 | 91 | 55 | 6 | 8 road slots, and spawners' vehicles left behind (25 asked for) |
| 12-26b OilCon002 | 195 | 42 | 141 | 12 road slots |

The logs do not name the kind of each slot without a body, so that column is
what is known to be among them, not a full account. The contracts of the
12-28 night with the alarm whose logs are not at hand were not looked at.

**Where the placed ones do grow** (OilCon002, OilCon052): they are the layers'
vehicles, loaded as she comes near each. In the original they are there from
the layer's load, asleep. That is not a leak.

## By kind: the original and the port

| Kind | The original | Level | The port |
|---|---|---|---|
| A layer's, when the layer goes | Its instance records are freed (0x82422978); that the objects go with them | Recovered code; Inferred | The same. **Fixed:** its slot and model's buffers stayed |
| A layer's, far off | Asleep: kept, with its place and health; body and model let go (0x82259B78). No car, tank or boat template is deleted by sleeping | Recovered code, recovered data | Model let go, body kept (but for those on a layer's patrol). **Differs, not changed** |
| The scripts' own (`Pg.Spawn`) | Stays until `Object.Remove` (0x8225ACB8), a load's reset (0x82211670), or the disposer below | Recovered code | The same but for the disposer. **Fixed:** a removed one's slot stayed |
| Road traffic | Kept within 200 m, taken past 250 m (0x82263318 kind 3) | Recovered code | The same (`road_population.rs`); slots used again already |
| Spawners' | Those that joined traffic past 160 m (0x82263318 kind 1); the rest not traced | Recovered code; Unknown | Taken when left alone past `TAKEN_BEYOND` with the owner asleep (invented, as before). **Fixed:** a slot stayed for every spawner met |
| Pursuit's, off the leash | Removed past 200 m, 400 m for boats and helicopters (0x82236588) | Recovered code | The same. **Fixed:** its slot stayed |
| Pursuit's, wrecked | Taken off the pursuit, and not sent to the removal queue there (0x82236588 with no health left); what takes it later: not traced | Recovered code; Unknown | Its body goes at once. **Differs, not changed**: a player may see the wreck vanish |
| Deliveries, and vehicles she gets out of | Put in the disposer's vehicle pool, below | Recovered code, recovered data | Stay |
| Other wrecks | No timed removal found (not a proof there is none) | Unknown | Stay with their layer |

### The disposer's vehicle pool, not ported

- Recovered code: the scripts' `Object.AddToDisposer` with "vehicle"
  (0x82333D28, 0x822572C0) puts an object in a pool of its own. So does a
  player getting out, if the vehicle was spawned, not placed, or is labelled
  as disposable (0x822644E0); getting in takes it out. So does a load let go
  from a winch, if nobody sits in it (0x82256CB0).
- Recovered data: the delivery scripts call it for the vehicle they bring.
- Recovered code: a pool starts with room for 80 and with its other rules off
  (`Pool80_Init` 0x82208000). When it is full, the one that weighs least (old
  and small on screen) goes for a new one (0x82246A08, 0x82247230).
- Inferred: that 80 is what the vehicle pool has in play. The one reader of
  the ini found to set a cap (0x822193D8) sets two other pools'.
- So the original too keeps up to 80 such vehicles. No log here has near 80 of
  them (13 the scripts spawned, at most). It would not have changed these
  counts, and no smaller cap was made up.

`disposer.rs` took the scripts' pools for the first three of the debris
manager's five. They are three others (`PgSysDisposer`, 0x82C2A5E4); its comment
is corrected.

## What changed

It is housekeeping of the port's own, no behaviour of the original:

- `ParkedVehicle::leave` marks one gone for good: with its layer, removed by the
  scripts that spawned it, left behind by a spawner, or dropped by a pursuit.
- `Scene::hibernate_vehicles` gives its model's buffers back;
  `Scene::put_vehicle` gives its slot to the next that loads, not while she
  sits in it or hijacks it.
- What was kept by the slot's number is forgotten when another vehicle takes
  the slot. `Scene::reused_since` tells it to each that keeps any:
  - `Game::forget_reused`: sunk, in the water, smoking wreck, turrets in
    motion; its guns' foe, lock, wire, clip, waits and cone; the fires and
    effects riding on it; a patrol's assault; those walking to board it; the
    grapple line; the prisoner she stows in it, the aimer she holds; the goods
    on its load bed (they keep their bodies where they lie, aboard nothing, as
    those fallen off do); its rotor's push on the plants.
  - `Hijacks::forget_reused`: the parts its template sets, its doors, its
    riders' looks.
  - `Autoplay::forget_reused`: the rides the bot has had or given up.
  Road slots were used again before this change, so could already keep the
  last car's: a car could count as sunk because the last one was.
- The `pace:` count leaves out empty slots, and a `vehicles by kind:` line each
  minute says whose the vehicles are, how many are placed and wrecked, and how
  many slots are empty.

Checked again on main c02867c6 (2026-12-28), which has got more since: nothing
new there is kept by a slot's number, so nothing was added to these lists.
- Air strikes: planes and shells have the scripts' guids, a fuse's target too;
  where the target is, is asked anew each frame (`Strikes::follow_targets`).
- Packed clips: unpacked blocks go by the clip's own number.
- Trespass: a mask for her alone; her vehicle is found by guid.
- Helicopters along a path: path and pilot go by the vehicle's guid.
- Markers raised over buildings: by the marker's handle.
- The bot's time over a pickup: by the crate (guid) and template of the pickup.

The alarm's limits are unchanged. It can still go off where a contract's layers
truly place many vehicles.

## Tests

`m2-alpha`: `a_vehicle_gone_for_good_leaves_its_slot_to_the_next`,
`a_layer_going_out_takes_its_vehicles_and_their_guids`,
`what_the_scripts_made_and_remove_is_gone_for_good`,
`traffic_elsewhere_takes_the_slots_of_what_was_left_behind`,
`a_pursuits_dropped_car_leaves_its_slot`,
`a_pursuits_gunship_off_its_leash_leaves_its_slot`,
`a_reused_slot_forgets_its_last_vehicle`,
`a_reused_slot_carries_none_of_the_last_ones_goods`,
`a_reused_slot_has_none_of_the_last_ones_doors_and_parts`,
`a_hijacked_vehicles_slot_is_given_to_no_other`,
`a_vehicle_in_a_reused_slot_is_one_she_has_not_had`,
`the_line_lets_go_of_a_slot_another_vehicle_has`,
`the_log_counts_vehicles_not_empty_slots_and_by_kind`. `m2-engine`:
`an_attached_effect_takes_its_owners_transform` (an effect let go stays put).
No test covers the game's call that lets the drawn effects go: they need the
archive.

## Play check

PmcCon001 on the bot, 18 minutes with two Retries. After each Retry `vehicles
by kind:` should show about as many vehicles as at the same minute of the first
try, and the empty slots should fall as the layers' vehicles load again. By
eye: after a Retry the jeeps at the villa stand, drive and look as before, with
no smoke, sound, open door or gun turn left from another vehicle, the soft-top
ones without the gun mount, and the bot takes one for a long way.
