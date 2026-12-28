# AI driving: road traffic, lanes, and how drivers react to a car ahead

This page covers how the 360 program's AI drives on roads. Much of this
is already ported, so it starts with an index of what the port has. It then
maps what the port does not have yet:

- the `CarDriveRoads` task around the traffic driver: joining the road,
  giving up, and leaving it;
- lane choice and lane changes;
- how a road driver reacts to a car close ahead: creeping, swerving,
  braking, spinning out.

The path follower's reach and point search, giving up when stuck, the
`Follow` role and how convoys and escorts are built are on
[ai-vehicle-following.md](ai-vehicle-following.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `driving-2026-12-01`).

## Already in the port

| What | 360 | Port (`m2-engine`) |
|---|---|---|
| Steering, throttle and brake toward a point | 0x822AC008 | `car_driver.rs` |
| Stopping a car | 0x822AA568, 0x822AA630 | `car_driver.rs` |
| `CarPursue` (running the target down) | 0x822ADE08 | `car_driver.rs` |
| `CarAttack` (fighting from where it stands) | 0x822ACB28 | `car_attack.rs` |
| `CarMove` along a path | 0x822AC458 | `path_move.rs` |
| Path search round obstacles | 0x822E64A8, 0x822E79F8 | `path_search.rs` |
| Road traffic driver: speed, car ahead, probe box | 0x822AAD80, 0x822B9440, 0x822B90A0 | `road_driver.rs` |
| Road vehicles out round the player | 0x822639A0 | `road_population.rs` |
| Points along the road network | 0x8223F3F8 | `road_ring.rs` |

The AI's inputs reach the car through one control queue
(`VehicleControl_Post`, 0x8229EC80: up to 512 entries of vehicle, input
hash, value). The inputs used here are throttle 0x460C5913, brake
0x55B8E0A1, handbrake 0x37086E0A and steering 0x3483DBF1, as
`car_driver.rs` already names them. Traced.

## The `CarDriveRoads` task

Weight 0.1; preconditions and effects are in
[ai-planner.md](ai-planner.md).

- **Start** (0x822ABF60) and **end** (0x822ABFC0) reset the mind's mover
  timer and its +0x38 value. Start, when there is a vehicle, calls
  0x8226D110 on the traffic manager (what that does is open). End hands
  the vehicle to the population registry (0x8226BA28, as
  `road_population.rs` already has it). Traced.
- **Think** (0x822ABD60), each think:
  1. The task fails (4) unless the mind is the vehicle's driver.
  2. A vehicle the traffic code does not know (0x82262CE8 gives
     nothing; Inferred: no road follower) fails. If it also sits in the parked
     list and the mind's +0x528 is over 10, the driver gets out first
     (0x822D2E80). Traced; what +0x528 holds is open.
  3. Off its road (follower flag +0x360 bit 0x40 clear), it counts thinks
     in the follower's +0x1BC. After 5 it brakes to a stop (0x822AA568).
     After 200, everyone gets out (`Vehicle_EveryoneOut`, 0x822ABD00)
     and the task fails.
  4. Joining the road (flag bit 0x20), it places the follower on its road
     (`RoadFollower_PlaceOnRoad`, 0x822BAB20). It then drives to the road
     point at 2 m/s (`CarMove`), again for up to 200 thinks. When those
     run out, everyone gets out and the task fails.
  5. On its road, the counter resets. If a car is close ahead, the
     reaction below runs. Otherwise the traffic driver steps (0x822AAD80,
     `road_driver.rs`).
  6. When the follower has finished its road (follower +0x1B8 bit 1), it
     drives back to the road point at 10 m/s, or stops once within
     √2 m of it (`RoadDriver_ReturnToRoad`, 0x822ABC78).

  The task never reports done; it runs until something else ends the
  plan. Traced.

## Lanes

### Choosing a lane (`RoadDriver_ChooseLane`, 0x822AA748)

Called by the traffic driver. Traced:

- It is skipped near a road's ends: progress under 0.0001 or over
  0.9999, or within 15 m of the end ahead. It is also skipped while
  lane changes are barred (follower +0x340 below 0).
- Up to four lanes are scored: the current lane, the wanted lane
  (+0x33C), and any lane the caller marks as open.
- Score = the gap to the car ahead in that lane, plus 0.2 × that car's
  speed. A lane with no car ahead scores 30. The wanted lane gets 8 more.
- If the best lane differs, the driver changes lane:
  - the lane-change flag is set (mind+0x70F bit 0x20), and two global
    values are cleared (0x8313425C, 0x831341C3);
  - the follower's blend counter (+0x1BA) is set to 100, and the target
    lane (+0x158) is signed by the way of travel;
  - the path is cleared (0x822E23B8) and the route rebuilt (0x822B9FF8).
- If the best lane is the wanted one and the flag was set, the flag
  clears and the same change runs.

### Neighbour lanes (`RoadDriver_CountBlockedLanes`, 0x822BA250)

For each lane next to the current one, it takes a merge point:

- 8 m back along the road;
- 6 m to the side (+6 for one neighbour, -6 for the other);
- only on a lane that runs the same way (the table at +0x198).

It counts the lanes where a car sits at that point (0x822B8430, within
15 m). It is skipped near the road's ends, by a share of the road that
is 6 × +0x20, capped at 0.75 once over 0.9. Traced. What +0x20 holds is
open; Inferred: the road's length scale.

### Switching when held up (`RoadDriver_SwitchLaneWhenBlocked`, 0x822AA9B0)

The traffic driver calls this with its hold-up reason. The tank road
think (0x822B78D8) calls it too. Traced:

- Reason 1 clears the lane-change flag.
- Reasons 4 (car ahead) and 5, with no lane change running and changes
  allowed:
  - if the wanted lane runs the same way as the current one, the follower
    moves to it;
  - if the driver is already in its wanted lane, the path is cleared and
    the route rebuilt.

## Reacting to a car close ahead

`RoadDriver_ReactToCarAhead` (0x822AB820) runs before the traffic driver
each think. It applies only when the mind's +0x70E bit 0x2 is set.
Traced (2026-12-09): the mind's set-up (0x822BDAD0) sets that bit when
its object has **no soldier record** (store 0x83654DCC), so only drivers
who are not soldiers (traffic, civilians) react to a car close ahead.
The 0x4 bit of the same byte is the plan runner's (0x822EA668): cleared
when a plan step starts, set when it ends.

### Measuring (`RoadDriver_MeasureCarAhead`, 0x822AB0B0)

It looks for the nearest car ahead in the same lane (0x822B8710). The
car must be within 50 m and within 8 m in height. It then works out:

- the closing speed: its own speed plus the other car's speed along the
  road;
- the time to reach it: the gap over the closing speed. Nothing happens
  when the closing speed is under 0.0001;
- how square the two cars are (the dot of the direction to it with the
  road's side axis);
- its own side offset from the road's centre line;
- whether the thing ahead has no vehicle class (0x82255118 gives 0).

Traced.

### Choosing a reaction (`RoadDriver_ChooseReaction`, 0x822AB710)

Nothing happens while the time to reach it is over 2 s. Otherwise one
random roll `r` (0 to 1) picks the reaction, which is kept in the
follower's +0x330. Traced:

| Condition, checked in order | Reaction |
|---|---|
| the thing ahead has no vehicle class | 2 |
| time over 1.975 s and `r` under 0.75 | 7 |
| side offset under 0.5 m and `r` under 0.25 | 3 |
| side offset under 1 m and `r` under 0.4 | 5 |
| otherwise | 4 |

Once chosen, a reaction runs every think until it ends. With no car
ahead any more, the reaction clears.

### The reactions

Every reaction starts a driver animation on the body controller, at
blend 200 (0x822D2920). There are three animations: 0xC48AF6BE for
reactions 1 and 2, 0xC1FC72DA for 4, and 0xE88767E7 for the rest.
Traced. What the animations show is open.

| Reaction | What the car does |
|---|---|
| 1 | Stops (wanted speed 0) and brakes fully. Not chosen above; what sets it is open. |
| 2, creep (`RoadDriver_ReactCreep`, 0x822AB358) | Below 5 m/s, more than 2 s and more than 7 m away: creeps on at 4 m/s. Under 5 s away, or itself under 2 m/s: stops and brakes. Otherwise drives on. |
| 3, spin | Handbrake on, steering full one way (-1), wanted speed 0. |
| 4, swerve (`RoadDriver_ReactSwerve`, 0x822AB580) | Rolls a count `n` from 1 to 15 once. If square on (dot over 0.997) and the time is under 2 - 0.1n s: switches to 3 (side offset under -0.5) or 5. Else, while the time is 0.1 s or more: aims 3 m to the side it is already on and drives at 15 m/s. Else brakes fully. |
| 5, brake (`RoadDriver_ReactBrake`, 0x822AB488) | While the time is 1 s or more: drives on at 15 m/s. Else steering full lock (-1), wanted speed 0, braking hard (0x822D3148). Past 1.25 m to the side: switches to 6. |
| 6, spin out | Steering full the other way (+1), handbrake on, wanted speed 1. |
| 7, jink | Steering full left and right in turn, one think each, five times; then switches to 4. |

Traced for the inputs and thresholds. The words "creep", "spin",
"swerve", "brake", "spin out" and "jink" are ours, from what the inputs
do. Inferred.

## Port today (2026-12-09)

- Lane choice (checklist 2) is in the port: `road_driver::choose_lane`,
  run each think in `roads.rs`.
- Re-traced in 0x822AA748:
  - lanes 0 to 3 are scored in order and the first best is kept (from
    -1);
  - clear scores 30 (0x820BB1F8), else the gap + 0.2 × its speed
    (0x820B8054); the wanted lane gets +8 (0x820CA19C);
  - nothing happens below 0.0001 or above 0.9999 of the road
    (0x820F8BB0), or within 15 m of its end;
  - a best that is the wanted lane changes only while the flag is set;
  - a best that is neither the wanted nor the current lane changes and
    sets the flag.
- Inferred:
  - the wanted lane is the lane it came out in, and after a junction the one it turned into
    (recovered since: 0x822BAB20);
  - the open neighbours are those with no car of theirs within 15 m of
    the point 8 m back (the 6 m side offset is not applied);
  - the blend counter and route rebuild are the port's own steering to
    the new lane's points.
- Not ported: checklist 1, 3's side offset, 4 (it only moves to a wanted
  lane, and a car in its wanted lane with the flag clear is already
  there), and 5.

## Port checklist

1. Wrap the traffic driver in the `CarDriveRoads` think:
   - driver check;
   - off-road: brake after 5 thinks; at 200, everyone out and fail;
   - joining: place on the road and drive there at 2 m/s for up to 200
     thinks, then everyone out and fail;
   - finished road: drive back to the road point at 10 m/s, stopping
     within √2 m.
2. Lane choice: skip near the ends, within 15 m of the end, or when
   barred. Score each lane as the gap ahead plus 0.2 × that car's speed
   (30 when clear), +8 for the wanted lane. Change to the best; on a
   change, set blend 100 and rebuild the route.
3. Neighbour-lane check at 8 m back and 6 m to the side, on same-way
   lanes only.
4. When held up (reasons 4 and 5), move to the wanted lane if it runs the
   same way.
5. Reactions to a car ahead within 2 s, 50 m and 8 m of height: the
   choice table and the seven reactions above, with their animations.
   Ported (2026-12-09): `m2-engine/src/car_ahead.rs`, run for every road
   traffic car in `m2-alpha/src/roads.rs` (all of them have drivers
   without a soldier record, so all pass the gate). Not ported: the
   driver animations, and the off-road counter (the port's traffic is
   always following its road points; it has no follower off-road flag).

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x822ABD60 | `TaskCarDriveRoads_Think` | The task around the traffic driver |
| 0x822ABF60 | `TaskCarDriveRoads_Start` | Resets; into the traffic registry |
| 0x822ABFC0 | `TaskCarDriveRoads_End` | Resets; out of the registry |
| 0x822BAB20 | `RoadFollower_PlaceOnRoad` | Puts the follower on its road |
| 0x822ABC78 | `RoadDriver_ReturnToRoad` | Back to the road point at 10 m/s |
| 0x822ABD00 | `Vehicle_EveryoneOut` | Riders then driver get out |
| 0x822AA748 | `RoadDriver_ChooseLane` | Lane scores and lane change |
| 0x822BA250 | `RoadDriver_CountBlockedLanes` | Merge-point check either side |
| 0x822AA9B0 | `RoadDriver_SwitchLaneWhenBlocked` | Move to the wanted lane when held up |
| 0x822AB820 | `RoadDriver_ReactToCarAhead` | Runs the chosen reaction |
| 0x822AB0B0 | `RoadDriver_MeasureCarAhead` | Gap, closing speed, time, offsets |
| 0x822AB710 | `RoadDriver_ChooseReaction` | The choice table |
| 0x822AB358 | `RoadDriver_ReactCreep` | Reaction 2 |
| 0x822AB580 | `RoadDriver_ReactSwerve` | Reaction 4 |
| 0x822AB488 | `RoadDriver_ReactBrake` | Reaction 5 |
| 0x8229EC80 | `VehicleControl_Post` | The AI control queue |

## Still open

- Reaction 1 (the gate is settled above).
- What the three driver animations show.
- The mind's +0x528 and the road's +0x20 scale.
- The junction flow control (stop lines), already noted open in
  `road_driver.rs`; the 360's side is now mapped in
  [roads.md](roads.md#passing-a-junction-traced-0x82234778).
