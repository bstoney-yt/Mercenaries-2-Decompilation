# A motorbike's front spring lies along its fork (issue 1752)

After [player-aboard-steering.md](player-aboard-steering.md) a full push of
the stick turned a motorbike as the original does, but half a push turned it
about a fifth too little. That note left it open.

**The cause:** the original springs a wheel along its model node's own up. A
motorbike's front wheel node leans back with its fork, so its spring's top is
further back and lower than straight above the wheel. The port took straight
up for every wheel. That put the bike's centre of mass, the middle of its
spring tops, 8 cm too far forward, which holds a bike straighter.

## Original

- **Wheel set-up** (recovered code, 0x8219EF90): takes the wheel node's
  matrix and moves it by the axle's `*WheelSuspCmpLength` along the matrix's
  second row, the node's up. That is the spring's top. The result is kept in
  the wheel (+0xB0; its place at +0xE0).
- **Each step** (recovered code, 0x8219F2D0 and 0x8219F510): the wheel casts
  and springs down that same row. The steering turns the wheel's heading
  about the body's up, not the fork's (0x821A0020).
- **Centre of mass** (recovered code, 0x8219BABC): the mean of the wheels'
  +0xE0 plus `CenterOfMassOffset`.
- **The Chopper** (model f762cfc3, from the disc's model): the front wheel's
  node leans back 31.5 degrees, the back one's is upright.
- **Verified in the running game** (its memory in Xenia, 2026-12-26): the
  front wheel held the same lean, and its spring's top at y 0.5747,
  z 0.877. The node (0.319, 1.034) moved 0.3 m along its own up is that
  point; straight up would be 0.619 and 1.034.

## Ours

`WheelSpec::up` (`crates/m2-engine/src/vehicle.rs`), set from the node by
`VehicleSpec::with_car_wheels`. The spring's top, its cast and the centre of
mass use it (`add_vehicle_turned`, `crates/m2-engine/src/physics.rs`).

**Inferred:** the drawn wheel and fork now move along the same line as the
spring squeezes (`lift_wheels`), so that they stay with the wheel the physics
has. How the original draws it (`CarSim_PlaceWheels`, 0x8219EE98) was not read.

## What else it changes

The code is the same for every `_CarPhysicsV2`. Of the 103 models read that a
`_CarWheel` template names, only eight motorbikes and the Sidecar Motorcycle
(19e2962e; which model it is, **inferred** from its wheels' places) have a
named node that leans, by 24 to 48 degrees in front. Every other vehicle's
nodes are upright, so cars and trucks keep their springs as they were. Two
of the 105 models were not found as assets of their own.

An AI's motorbike takes it too: the wheel set-up does not ask who rides.

## Measured

The Chopper; the original recorded in Xenia, 2026-12-26, the stick held right
for a second. Ours is headless on flat ground, with the bike's whole record
and its wheel nodes' places (the earlier note's bike had three guessed
values; none is left). Nothing was fitted.

| Push | Original | Spring straight up | Along the fork |
|---|---|---|---|
| half, 21 km/h, most turn | 9 deg/s | 7.2 (-20%) | 8.6 (-4%) |
| half, 50 km/h | 9 | 6.7 (-25%) | 8.5 (-6%) |
| full, 21 km/h | 59 | 54.7 (-7%) | 58.4 (-1%) |
| full, 50 km/h | 57 | 56.1 (-2%) | 57.4 (+1%) |
| half, 21 km/h, most lean | 2.8 deg | 2.1 | 2.7 |
| half, 50 km/h | 3.0 | 2.0 | 2.7 |
| full, 21 km/h | 18.5 | 18.1 | 18.3 |
| full, 50 km/h | 20.2 | 19.8 | 20.7 |

30, 60 and 144 frames a second come within 0.6 deg/s of each other: the
physics runs in whole ticks of 1/60 s.

As a check on the headless ride, the same bike with its spring straight up and
without what a player aboard adds rides within 15% of what our build of
2026-12-26 was measured to in play, on all four pushes.

## Read again and found the same

While looking: the pad's dead zone and circle, the input's shaping
(0x82189AC8), the wheel's easing (0x821A020C), the tyres' coefficients
(0x8219FB08), the axles' push and where it lands (0x8219FE80, 0x821A08D8), the
springs, the damping and boost (0x8219D0B8) and the balance (0x8219D800). The
vector parts that earlier rounds could not read were decoded for this, so the
**Inferred** that a spring pushes along the contact's normal is now read from
the code (0x8219F6F8). No difference was found in any of them.

## Open

- Other motorbikes, the sidecar, the left side, 70 km/h and over: not
  measured. The sidecar has no headless ride against the original at all.
- The port's balance runs before the axles push, the original's after them
  (0x8219EBF0). Its front wheel points by the angle of the step before
  (0x821A0020). Neither was changed.
- On the half push the port turns a little further in all (10.1 degrees
  after 2 s from 21 km/h against 9.4), on ground that is flat where the
  original's was not.

## Verification

`a_choppers_front_spring_lies_along_its_fork`,
`a_player_on_the_chopper_turns_it_as_the_original_at_any_frame_rate`,
`the_choppers_turn_and_lean_grow_as_the_originals`,
`the_chopper_rides_as_our_old_build_was_measured`,
`springs_go_where_the_templates_car_wheels_say`. In play: ride a motorbike
with half a push and a full push at about 20 and 50 km/h, and look at its
front wheel and fork standing and over bumps.
