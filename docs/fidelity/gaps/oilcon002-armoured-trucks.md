# OilCon002: the armoured trucks stand parked, one marker

Seen in the play test of 2026-12-24 (hostage part of the contract): the
armoured trucks stood parked near each other, and only one had a yellow
marker. The player remembers all three driving, with markers, while guessing
which one holds the hostage. Found by reading the logs and the port's code;
no game files were at hand. Changed 2026-12-25; not yet played.

Class: Functional bug. Priority: P2.

## Markers: what the scripts ask for

Read from the mission log of that session (what the game's own script
printed and called), so this is seen, not guessed:

- There are **four** trucks, `ArmoredTruck_OilCon002_Target01` to `04`
  (0xd4ecd to 0xd4ed0), not three.
- Their layer came in at t = 2251.6. From t = 2275.5 the script blips **one
  truck a second**, 19 times, in an order that looks random, each time under
  a new name (the truck and a number: 4, 14, 24 ... 184).
- At t = 2293.5 it marks **one** truck, Target04, as the objective. That is
  the yellow marker that was seen. No marker for the others is asked for.

| Truck | Numbers it was blipped with |
|---|---|
| Target01 0xd4ecd | 4, 44, 64, 94, 164, 174 |
| Target02 0xd4ece | 34, 54, 74, 84, 114, 144 |
| Target03 0xd4ecf | 104, 184 |
| Target04 0xd4ed0 | 14, 24, 124, 134, 154 |

So one marker on the minimap after the guessing is what the scripts ask for.
Whether several trucks' blips should be up at once during it depends on how
long the script leaves each up, which the log did not say.

**"Set before its object exists": not the cause.** The trucks' models were
read later, as the player came near, but the scripts' world had the trucks
from the moment their layer came in, 24 s before the first blip: the script
found each by name, which the port answers only for objects of a layer that is
in. A blip or marker goes where that object is, drawn or not, and one on an
object that isn't there at all is kept and shows once it is
(`m2-alpha` `mission.rs` `radar_views`, `marker_views`). That already held; a
test now pins it. Why the blips were not noticed is **Unknown**. She had just
had the third post delivered, near [2088, 1784], and Target04 stood near
[2558, 1164], some 780 m off. A blip out of the minimap's range is kept on its
rim only when the script asks for that (Recovered code: 0x823879D0,
0x82389090), and the log did not say whether it did.

## Driving

- **Original:** what orders these trucks have is **Unknown** without the
  game's files. No script command for any of them is in the log, so if they
  drive, the order is most likely in their layer (Inferred; a script call the
  log does not show is not ruled out). A mind takes its patrol from the
  `AiPatrol` store (Recovered code: 0x83652584, `Goals_SetPatrol` 0x822D0AD0,
  [ai-vehicle-following.md](../ai-vehicle-following.md)) and drives it with
  `MindPathMove` (0x822B4538). Recovered data: placed vehicles do carry
  such records (68 boats; PmcCon003's tank `PMC003_AMX_01`).
- **Ours, before:** a placed vehicle's own `AiPatrol` was used for boats
  only. For a car or a tank it was skipped on purpose as not a person's
  (`m2-engine` `world.rs` `add_people`) and nothing else read it, so such a
  vehicle stood for good. The mapped notes list `MindPathMove` as ported
  without saying so.
- **Ours, now:** a car or tank placed with a patrol of its own drives it, at
  its `Haste`, while a driver is aboard (`world.rs` `VehiclePatrol`,
  `m2-alpha` `traffic.rs`). It is still put out by the layers or the scripts,
  once.
- **Not shown:** that the four trucks carry an `AiPatrol`. If they do not,
  this does not move them, and the fault is still open. **No fix is claimed
  for the trucks until a play or the check below shows it.**

Inferred: a land vehicle's record is used as a boat's is. The port's own, as
for its other patrols: a path whose ends are apart is driven once and the
vehicle parks at its end, and an armed one leaves its path for a foe.

Invented: once the scripts send the driver somewhere, tell them to stop,
idle, attack or get out, or clear their goals, the layer's patrol is over
until the layer is loaded again (`traffic.rs` `take_orders`, `mission.rs`
`ordered_off_patrol`). Such a vehicle stays where the order leaves it, as
placed cars and tanks did before they had patrols. Whether the 360's goes
back to its patrol is **Unknown**: to settle it, find what the mind does with
the mode at +0x730 when its goal list empties (0x822CEE48, 0x822CF020).

This reaches every contract with such a vehicle, not OilCon002 alone.

## Check without playing

With an install:

```text
cargo run --release -p m2-engine --example stateboats -- "<install dir>" vz_state_oilcon002_objectives02
```

The `land` lines list the layer's trucks, each with its path entity, points
and `Haste`, or `-` when it has no patrol.

## What the log says now

- `mission vehicle 0x...`: for each of the scripts' vehicles as it comes into
  play: whether a driver is aboard, and its patrol, or that it has none. Again
  when a driver comes or goes or the scripts take it off its patrol.
- `mission: radar blip ...`: each blip put up on an object, where that is, how
  far from her, whether it is kept on the rim, and when it comes off and after
  how long; or that its object isn't in the world yet.

## Play check

Reach the hostage part (three listening posts delivered). While the line
about the trucks plays, watch the minimap for a blip jumping from truck to
truck, then for one marker staying. Go to the trucks: all four should be
driving. Send the log either way.

## Not looked into

The test bot fails this contract too (timeout, then contract cancelled).
Whether the parked trucks are why is not known.

## Tests

- `a_placed_trucks_own_patrol_is_its_order` (`m2-engine` `world.rs`)
- `a_placed_truck_drives_its_own_patrol_while_it_has_a_driver`,
  `a_placed_trucks_patrol_is_no_spawner`,
  `a_truck_put_out_again_starts_its_patrol_afresh`,
  `the_scripts_orders_end_a_placed_trucks_patrol`,
  `the_log_names_each_trucks_order`,
  `a_trucks_order_is_logged_again_when_its_driver_comes` (`m2-alpha`
  `traffic.rs`)
- `a_drivers_orders_take_their_truck_off_its_patrol` (`m2-alpha`
  `mission.rs`)
- `a_blip_and_a_marker_put_up_before_their_truck_show_once_it_is_there`,
  `the_log_follows_each_blip` (`m2-alpha` `mission.rs`)

All use made-up data. Before: the truck with a patrol goes 0 m in 10 s.
Now: over 50 m.
