# OilCon002: the armoured trucks stand parked, one marker

Seen in the play test of 2026-12-24 (hostage part of the contract): the
armoured trucks stood parked near each other, and only one had a yellow
marker. The player remembers all three driving, with markers, while guessing
which one holds the hostage. First looked at from the logs and the port's
code alone (changed 2026-12-25); then from the contract's script and the
layer's data (2026-12-27), which corrected this note; then from a measured
comparison with the original (2026-12-27, [why they stood](#why-they-still-stood)).
Not yet played.

Class: Functional bug. Priority: P2.

## What the original asks for

From the contract's script (vz_e11703e1; line numbers are of the listing in
the research folder) and the 360 disc's layer data.

| Step | Script | In the port |
|---|---|---|
| The trucks' layers come in | `LoadVansLayer`, 358 | works (seen in the log) |
| 2 s later one of the **four** trucks is picked at random as the hostage's | `StartVansMoving`, 379 | works |
| The three posts are blipped, cyan (0, 255, 255), pulsing from size 2 to 10, till the search ends | `NetSafeStartHack`, 1207 and 1208 | **was lost; now works** |
| 12 s into the search **all four trucks are blipped at once**, for 10 s: orange (255, 200, 0), size 8, kept on the minimap's rim, fading in and out | `HackVans`, 1299 | **was lost; now works** |
| Then one truck at random each second, up for 0.9 s, till 40 s | `HackRand`, 1322 | **was lost; now works** |
| Earlier, until all the posts are placed (`bCheckActive`, 88 and 1569): a delivered post moved more than 10 m off its spot is blipped, red (255, 0, 0), icon `HUD_objective_action`, pulsing up to size 15, for 5 s | `PostAlert`, 1931 and 1932 (from `CheckPost`, 1693) | **was lost; now works** |
| When the search ends every such blip goes and the one picked truck gets the objective's marker | `StartHijackObjective`, 496 | works: the one marker that was seen |
| The trucks drive | **no script call**: the layer's own `AiPatrol` | taken since 2026-12-25, but they stood; [fixed since](#why-they-still-stood), not yet seen in play |

**Why the blips were lost.** The script calls the minimap widget itself
(`Minimap:AddObjectiveWithGuid`, `:DeleteObjective`). The widget hands that
to its native (`_GuiInternal.MinimapAddObjective`, 0x82320DF0), which puts
the blip on the radar (Recovered code: 0x82388580). In the port the
contracts' widgets draw nothing, and a blip reaches the drawn radar only by
the copy the HUD's interface sends for co-op
(`Net.SendEvent_AddRadarObjective`). These calls send none. The log lines
below are the script's calls, not blips that were drawn.

**Now** (`m2-game` `minimap_calls.rs`): what a script adds to the widget
itself goes on the drawn radar, and the widget's `DeleteObjective`,
`AnimateObjectiveSize` and `AnimateObjectiveAlpha` (0x82321168, 0x823213F0)
act on such blips, and on no others. The script animates them through the
HUD's interface (`Hud.Radar:AnimateObjectiveSize` and `...Alpha`,
vz_7f4bf50e lines 305 and 346), which calls the widget's own. Of the scripts
only this one adds blips so, at the four places in the table.

Run with the original's scripts, without the game around them: none of the
four trucks was on the radar before; now all four are from 12 s, one at a
time from 22 s, none at 41 s. The posts' and the alert's blips were not in
that run (no such objects in it); they are read from the script and tested
with made-up ones.

So "all marked while guessing, one marked after" is what the original does.
All four are marked together for 10 s, not for the whole search.

## The first look, from the log

Read from the mission log of that session (what the game's own script
printed and called), so this is seen, not guessed:

- There are **four** trucks, `ArmoredTruck_OilCon002_Target01` to `04`
  (0xd4ecd to 0xd4ed0), not three.
- Their layer came in at t = 2251.6. From t = 2275.5 the script blips **one
  truck a second**, 19 times, in an order that looks random, each time under
  a new name (the truck and a number: 4, 14, 24 ... 184).
- At t = 2293.5 it marks **one** truck, Target04, as the objective. That is
  the yellow marker that was seen.

| Truck | Numbers it was blipped with |
|---|---|
| Target01 0xd4ecd | 4, 44, 64, 94, 164, 174 |
| Target02 0xd4ece | 34, 54, 74, 84, 114, 144 |
| Target03 0xd4ecf | 104, 184 |
| Target04 0xd4ed0 | 14, 24, 124, 134, 154 |

**"Set before its object exists": not the cause.** The trucks' models were
read later, as the player came near, but the scripts' world had the trucks
from the moment their layer came in, 24 s before the first blip: the script
found each by name, which the port answers only for objects of a layer that is
in. A blip or marker goes where that object is, drawn or not, and one on an
object that isn't there at all is kept and shows once it is
(`m2-alpha` `mission.rs` `radar_views`, `marker_views`). That already held; a
test now pins it. The blips were not seen because they were never on
the drawn radar (above).

## Driving

- **Original:** the contract's script gives the trucks' drivers no order to
  drive. Recovered data: each truck has an `AiPatrol` of its own in
  `vz_state_oilcon002_objectives`, and two riders, one of them the driver
  (table below). A mind takes its patrol from the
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
- **Not shown:** the trucks driving in play. The data is what the code
  above takes, and tests on made-up data drive such a truck, but nobody has
  watched these four since.

| Truck | Path entity | Points | Length | Gap between its ends | Truck to path |
|---|---|---|---|---|---|
| Target01 0xd4ecd | 0xd4ec9 | 169 | 4.0 km | 10.8 m | 5.0 m |
| Target02 0xd4ece | 0xd4eca | 137 | 2.8 km | 7.5 m | 3.7 m |
| Target03 0xd4ecf | 0xd4ecb | 166 | 4.5 km | 7.2 m | 2.7 m |
| Target04 0xd4ed0 | 0xd4ecc | 107 | 3.0 km | 10.9 m | 14.0 m |

Each `Haste` is 0.175, which the port makes 8.75 m/s. The gaps are inside
the port's 20 m for a closed path, so each goes round and round. The trucks'
`HibernationControl` distance is 425 m, so the original has them awake from
510 m off (1.2 times that) and nearer. The port follows that now (below).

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

## Why they still stood

Measured on 2026-12-27: Chris standing at the contract's start for the first
2 minutes of the hostage part, the original in Xenia (6 runs) against the port
at 9c3bd18a, which had the patrols (5 runs).

| Truck | From the start | Original | Port at 9c3bd18a |
|---|---|---|---|
| Target01 | 564 m | asleep, not compared | not compared |
| Target02 | 228 m | 906 m | 17 m, then stood |
| Target03 | 315 m | 910 m | 0 m |
| Target04 | 366 m | 337 m in 44 s | 0 m |

The distances are recovered data: the trucks' places in the layer and
`Starter_Oil0_Start1`, where the script's checkpoint puts the hero. Two faults
of the port, neither in the patrol itself:

1. **Trucks 3 and 4 were never loaded.** The port loaded the scripts' vehicles
   within 300 m of the hero (invented). The original has an object awake
   inside 1.2 times its `Distance` (Recovered code: 0x8285B030,
   [hibernation.md](../hibernation.md)), for these 510 m. Now a scripts'
   vehicle is loaded as far as it is awake, and within 300 m as before
   (`m2-alpha` `mission.rs` `wanted_at`). One the scripts keep far under the
   island is still not.
2. **AI cars could hardly steer.** Each tick the game cleared the inputs of
   every vehicle but the hero's, then had the AI drivers drive. Each clearing
   put the front wheels straight, so they only ever got one tick's swing over:
   0.08 rad of the 1 rad the AI handling allows. Truck 2's path turns off
   nearly square 7 m from where it stands. In the original a car keeps each
   input until the next message for it (Recovered code: 0x82189AC8), and the
   message that clears them (0x6C5F1491) comes as a driver leaves. Now only a
   vehicle nobody drove that tick is cleared (`game.rs` `clear_undriven`). A
   truck the scripts took off its patrol was parked each tick before their
   move drove it, with the same effect; now only if no move drove it
   (`traffic.rs` `park_ordered`).

That truck 2 then stopped against something across the street is **inferred**:
no run's log was read. A stand-in truck (made-up body, flat empty ground) on
the four real paths fits it: with the old order it covers 16.5 m in the first
6 s, straight on past the turn. In 2 minutes:

| Path of | Original | Stand-in, old order | Stand-in, now |
|---|---|---|---|
| Target02 | 906 m | 366 m | 859 m |
| Target03 | 910 m | 484 m | 858 m |

It goes at about 26 km/h now, the original at 27.4. That is not a measurement
of the port's trucks. Measured since: trucks 2 and 3 go 750 and 742 m, truck 4
194 m of 337, and they stand 11, 11 and 29 % of the time. That looks like a late
start: [traffic-turns-and-lanes.md](traffic-turns-and-lanes.md#the-armoured-trucks).

**Asleep, they stand.** Past 1.2 times its `Distance` and 7 m the original
puts an object to sleep (Recovered code: 0x82259B78). A truck on its own patrol
now stops where it is then (`traffic.rs` `asleep`). **Inferred:** awake again it
goes on along its path from there. Where the original's patrol takes up again
is not traced or compared.
Target04 gets that far after about 44 s. Other vehicles are left as they were:
those still drive on.

### The late start

Measured since, the same scene. The time not driving is the same number of
seconds for all three trucks, so it is one late start:

| Port at | Report of the comparison service | Trucks set off after | Processor load, mean (most) |
|---|---|---|---|
| 5c6a3955 | 20261227-233421-trucks-pr1841 | about 13 s | 13 % (25 %) |
| 5c6a3955 | 20261228-071213-trucks-5c6a3955-again | 28 s | 69 % (100 %) |
| f91e395e | 20261228-061101-trucks-f91e395e | 27 s | 30 % (59 %) |
| f91e395e | 20261228-064503-trucks-f91e395e-again | 31 s | 62 % (100 %) |
| f91e395e | 20261228-083252-b-trucks-1843-prio | about 13 s | 65 % (100 %) |
| 5c6a3955 | 20261228-085447-a-trucks-1841-prio | about 12 s | 73 % (100 %) |

**These settle no cause.** The first four are marked provisional: the load was
not controlled, and they are not to be used to compare two commits. The last
calls its own timings unreliable and gives no verdict. In the last two the game
ran at 6 to 17 frames a second; the others did not record that.

- The delay does not follow the load alone: 13 s at 13 % and at 65 %.
- Both commits have short and long delays, so nothing here shows that the commit
  matters, or that it does not.
- **Inferred:** how much of the machine the game itself gets plays a part. The
  last two are named as runs at a raised priority, and both were short; the first
  was too, at the normal one on an idle machine. No run was made to test it.

**What they wait for, read in the port's code:** no scripts' vehicle is asked for
until the search of the whole archive for vehicle models is done (`mission.rs`
`Fleet::sync` returns until `scene.catalogue` is in), and then its model is
read. The search is 12 to 14 s of work on a desktop (`cache.rs`), so a busy
machine takes longer. Its result is kept for the next start; a fresh folder has
none. **Inferred:** that the measured runs had none kept, so that this search is
the wait. The `catalogue:` line below tells.

The original has no such search: an object wakes once the models its own
components name are read (Recovered code: `Hib_CanWake` 0x8225A368,
[hibernation.md](../hibernation.md)). Recovered data: the four trucks are of one
template, which names its model, so they would not need the search. **Left as it
is** until a log shows the search is the wait.

**The Retry** the original was brought there by does not matter: with the
`AllPostsPlaced` note the script calls `LoadVansLayer` (line 102) as it does
after the last delivery (line 1585), and neither gives the trucks an order.

**Reach.** Both faults are wider than this contract. The steering one held for
every car the layers, scripts, armies and road traffic drive (not a pursuit's
cars, which were never cleared), and it also kept their gearboxes out of
reverse.

**How many (invented).** At most 24 scripts' vehicles are in play within 300 m,
as before; those farther off never counted. One farther off now loads only
while fewer than 24 are in play near and far together. Far ones never keep a
nearer one from loading, so there can be more than 24 in all: say 24 far
ones loaded first, then 24 near ones.

## Check without playing

With an install:

```text
cargo run --release -p m2-engine --example stateboats -- "<install dir>" vz_state_oilcon002_objectives
```

The `land` lines list the layer's trucks, each with its path entity, points
and `Haste`, or `-` when it has no patrol. (`..._objectives02` holds only
paths and places.) It reads the PC's archives only; the figures above were
read from the 360's, so the PC's are not compared.

## Left as it is

Found on the way. Each reaches other contracts, so none was changed here:

- Blips the HUD's interface adds with `bDontNetSync` set (the ones objects
  such as tanks, helicopters and AA guns ask for) send no co-op copy, so they
  never reach the drawn radar.
- `Hud.Radar:AnimateObjectiveSize`, `...Alpha` and `...Sonar` on the
  blips the interface itself adds do nothing in play (on those a script adds
  to the widget the first two now work, see above): the scripts' interface
  takes the place of the port's `Hud.Radar`, and its widget calls lead nowhere.
  `hud-markers.md`, `lua-natives.md` and `coverage.md` count these
  animations as served; that holds only where the scripts' HUD is not loaded.
- Two scripts take an interface blip off with `Minimap:DeleteObjective`
  (vz_b2cec5f5 "Reporter", vz_19e7552d "Enter office"); it stays up.

## What the log says now

- `catalogue: read from the last run's in N s`, or `searched for in the whole
  archive in N s`: how long that search held up what waits for it.
- `mission vehicle 0x...: its model read N s after it was asked for`.
- `mission vehicle 0x...`: for each of the scripts' vehicles as it comes into
  play: whether a driver is aboard, and its patrol, or that it has none. Again
  when a driver comes or goes or the scripts take it off its patrol.
- `mission vehicle 0x... falls asleep` and `... is awake`: a truck with a
  patrol, as the hero gets far from it or near.
- `traffic 0x...: follows its path`: once for each truck, as it sets off.
- `mission: radar blip ...`: each blip put up on an object, where that is, how
  far from her, whether it is kept on the rim, and when it comes off and after
  how long; or that its object isn't in the world yet.

## Play check

Before the last listening post is delivered, move a delivered one more than
10 m: a red blip should pulse there for 5 s. Then reach the hostage part
(three posts delivered). During the search, watch the minimap: the three
posts pulse in cyan; from about 12 s four orange blips together for 10 s, then
one jumping from truck to truck, then one marker staying. Blips of far trucks
sit on the rim. Go to the trucks: all four should be driving, round corners
too. One more than about 510 m from you stands until you come nearer (Target01
does at the contract's start). Keep the log lines that begin `mission vehicle`,
`traffic 0x`, `ai handling` and `mission: radar blip`. Also watch road traffic
and an army's patrol cars take a few corners: they steer harder now.

## Not looked into

The test bot fails this contract too (timeout, then contract cancelled).
Whether the parked trucks are why is not known.

## Tests

- `a_script_blips_several_trucks_at_once_and_takes_them_off`,
  `a_scripts_blips_are_animated_through_the_interface`,
  `what_a_call_leaves_out_takes_the_widgets_defaults`,
  `a_blip_added_again_keeps_its_animation`,
  `the_interfaces_blips_are_left_as_they_were`,
  `with_no_minimap_class_nothing_is_followed` (`m2-game` `minimap_calls.rs`)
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

- `a_placed_truck_gets_round_a_corner_of_its_patrol`,
  `a_placed_truck_past_its_distance_is_asleep` (`m2-alpha` `traffic.rs`)
- `an_ai_drivers_steering_builds_up_and_an_empty_cars_is_cleared` (`m2-alpha`
  `game.rs`)
- `a_vehicle_awake_past_the_reach_is_loaded`,
  `far_vehicles_never_keep_a_near_one_from_loading`,
  `the_scripts_sleeping_vehicles_are_told_to_the_traffic` (`m2-alpha`
  `mission.rs`)
- `a_truck_sent_off_its_patrol_gets_round_a_corner`,
  `a_truck_asleep_is_held_and_goes_on_awake` (`m2-alpha` `traffic.rs`)

All use made-up data. Before: the truck with a patrol goes 0 m in 10 s.
Now: over 50 m. With the old order of clearing and driving, the truck at the
corner runs 40.6 m on; now under 20 m. No test runs the game's own tick, which
needs an install: the tests call the functions it calls, in its order. That it
calls them (the clearing after the drivers, the hold, the list of those asleep)
is checked by reading only.
