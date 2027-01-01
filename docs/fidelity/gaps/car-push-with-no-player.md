# The engine's push of a car no player is aboard (issue 1741)

OilCon002's armoured trucks covered less way than in the original. The
original pushes a car with its engine in one of two ways, by whether a
player's character is aboard. The port used the player's way for every car.

Class: Behavioral discrepancy. Priority: P2.

## Original

**Recovered code**, read from the disassembly for this change.

1. **Which push.** The car's step (0x8219EBF0) asks the vehicle whether a
   player is aboard (vtable +0x30, 0x8219EDA0; the answer is 0x8217DC30).
   With one it runs 0x8219C7A8 (0x8219EDD4), with none 0x8219C518
   (0x8219EDF4).
2. **The push of 0x8219C518** is an impulse, each step:

   body's mass x net engine torque x 0.025 x fade x footing x PIT x step

   along the hull's ahead axis. It is given at a point 2 m ahead of the
   centre of mass on that same axis, so it turns nothing.

   | Factor | What | Where |
   |---|---|---|
   | mass | the chassis body's | 0x8219C6C4 (0x8262C120) |
   | torque | the engine's, less its drag; before the gear ratio, and kept while the clutch delay runs (0x821A074C..0x821A07C8) | car +0x9C |
   | 0.025 | constant | 0x82DE8C38 |
   | fade | (`MaxSpeed` - level speed) / (0.1 `MaxSpeed`), 0 to 1 | 0x8219C664..0x8219C6E0 |
   | footing | car +0x178, by the ground's slope | 0x8219C6CC |
   | PIT | 0 while the PIT timer (+0x27C) is over 1e-4, else 1 | 0x8219C6D4..0x8219C70C |

3. **Its gates.** Under half its wheels touching the ground, neither the
   engine nor the push runs (0x8219C614..0x8219C624; 0x8219C338 counts the
   wheels that 0x8219F664 marked as touching). With the brake at 0.9 or
   over, the engine runs but there is no push (0x8219C648..0x8219C650).
   Nothing in it reads the handbrake.

## Ours

Before: torque x gear ratio / wheel radius at the wheels, nothing during the
clutch delay or on the handbrake, for every wheeled vehicle.

Now `Physics::drive` works out the push behind the same gates and
`push_unridden` gives it (`crates/m2-engine/src/physics.rs`), for every car
and motorbike no player's character is aboard: traffic, pursuers, convoys,
and a car that stands empty, whose engine only drags. The switch is
`Physics::set_player_aboard`, told each tick. A car with a player aboard, as
driver or passenger, keeps the wheel drive as it was.

The brake the gate reads is the stick held against the gear, or the amount a
driver sends beside the throttle (`VehicleControls::foot_brake`). Road traffic
sends that brake at 1 (Recovered code: message 0x55B8E0A1, posted by
0x822D3148) in two places:

- **For a car close ahead**: its reactions 1, 2 and 5 (for 2 at 0x822AB358,
  for 5 at 0x822AB488; for 1 see [ai-driving.md](../ai-driving.md)).
- **When it holds**: it wants under 0.5 m/s (0x822AB038, `road_driver::HOLD`),
  as at its road's dead end or with something just ahead of it. The 360 posts
  throttle 0 (0x822AB04C), then brake 1 (0x822AB058).

How such a car is stopped is as before, by the port's handbrake. That is
**invented** for the hold: the 360 lets the handbrake go there (0x822D3058
posts 0x37086E0A at 0 before the throttle) and stops the car by its brake.

The examples `drivetest`, `handlingtest`, `steertest` and `biketest` and the
drive off a ledge in `--gravity-check` measure her vehicle, so they say she is
aboard, which also shapes her steering and steadies it.

A light car gathers speed more slowly than before, a heavy one faster: the
push no longer goes by the car's weight.

## Measured

Headless: our `Traffic::drive`, driver and physics on the trucks' own patrol
points, on flat ground with no other vehicles, 60 steps a second. The truck
has 7,000 kg, its own body box, 0.42 m wheels and a torque split of 0.5.

| Truck | Before | Now | Original (mean of 6 rides) |
|---|---|---|---|
| Target02, 2 minutes | 840 m | 909 m | 906 m |
| Target03, 2 minutes | 833 m | 912 m | 910 m |
| Target04, 44 s | 289 m | 330 m | 337 m |

The original's figures are recorded Xenia rides, from the comparison service's
report `20261229-103503-pr1897-pair-1529` (scene `trucks-oilcon002`; the build
it set beside them was our 8ddf01d3). They had the real ground and traffic, so this shows the size
of the change, not a match in the game.

## Open

- **The engine's drag under its best speed has the other sign.** Recovered
  code: it falls from 0.10 of the most torque at the best-torque speed to
  0.05 at idle (0x821A0688..0x821A06C4: 1 / (idle - best) x -0.05 at
  0x820F8E2C). `EngineTuning::step` lets it rise to 0.15. Left as it is:
  a study measured the trucks 34 to 39 m past the original over 2 minutes
  with both changes, so something else that slows them may be missing.
  That is **inferred**; nothing was found.
- **The player's push and the PIT timer.** The port holds the player's push
  too while that timer runs. No read of the timer was found in 0x8219C7A8.
  Not changed.
- Road traffic can still jam at a junction by chance. In the headless pair of
  one-way roads (`round_the_one_way_pair`, seeds 1 to 100, 2 minutes) one car
  or more stood at the end for 4 seeds with the old push, for 2 with this one
  while the hold sent no brake, and for none since it does. That is few enough
  to be chance; it doesn't show that jams are gone.
  `traffic_at_a_junction_of_one_way_roads_keeps_moving` asks for none in its
  eight seeds, as before; its fifth jams without the hold's brake. It no
  longer tells the old one-way rules from the new: with those put back no seed
  of 40 jammed, with the old push as with this one before the hold sent its
  brake.

## Verification

In `physics.rs`:
`a_car_no_player_is_aboard_is_pushed_by_its_engine_not_its_wheels`,
`a_clutch_or_handbrake_stops_a_players_push_only`,
`a_brake_held_at_nine_tenths_leaves_out_the_push_with_no_player`,
`a_car_with_under_half_its_wheels_down_has_no_push_with_no_player`,
`a_struck_car_has_no_push_with_no_player_till_its_timer_is_out`,
`a_push_with_no_player_fades_by_max_speed_and_slope`. In `traffic.rs`:
`a_truck_on_its_patrol_gathers_speed_by_its_engines_own_push`. In
`roads.rs`: `a_car_braking_for_one_ahead_gets_no_push_as_it_rolls_back`,
`a_car_that_holds_gets_no_push_whichever_way_it_rolls`.

In play: watch the trucks in OilCon002's hostage part, watch road traffic and
a pursuit, and drive a car, which must feel as before.
