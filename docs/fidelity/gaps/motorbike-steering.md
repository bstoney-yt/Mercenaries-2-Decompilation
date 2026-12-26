# Motorbike steering far too sharp (behavioral discrepancy, P1)

Issue 1752, seen 2026-12-24 on bikes in the city, OilCon021's Devastator
among them: a small push of the stick threw the bike hard to one side.
**The cause was found on 2026-12-26:
[player-aboard-steering.md](player-aboard-steering.md)**; what follows is the
earlier state. The steering code follows the mapped
rule; one departure in how its record was read is corrected, and whether
any bike's record met it is not known here (no game data on the machine
that made the change).

1. **Original** (consumer traced earlier, not read again for this note; see
   [vehicle-physics.md](../vehicle-physics.md)):
   - A bike is a `_CarPhysicsV2` (vtable 0x820C8560) and has no steering
     rule of its own. Each front wheel (0x821A020C) heads for stick x
     `SteerMaxAngle`, less `HighSpeedSteerLoss` x its speed's share of
     `MaxSpeed`. It swings there at `LowSpeedSteerSpeed` standing, eased to
     `SteerSpeed` at `LowSpeedLimit`, or eases by `SteeringInertia` if that
     is 0 or more.
   - Its balance (0x8219D800) leans it and damps its yaw. On the ground its
     own steering term turns it only in a wheelie.
   - The pad's left stick across goes through `Pad_StickToCircle`
     0x8242DED8: about 0.60 for half a push
     ([animation-system.md](../animation-system.md)).
2. **Ours:** the same wheel rule (`Handling::steer`,
   `crates/m2-engine/src/tuning.rs`) and balance (`hold_bike`,
   `crates/m2-engine/src/physics.rs`), with the bike's own record.
3. **Where ours differed or differs:**

   | What | Effect | State |
   |---|---|---|
   | A 0 or missing `LowSpeedSteerSpeed` dropped the low speed, so the wheel swung at `SteerSpeed` from a standstill; a 0 or missing `SteerSpeed` or `SteerMaxAngle` (or a lock of 1.5 or more) dropped the whole record for the defaults: 1 rad at 5 to 10 rad/s | Sharper | Corrected: each field as the record has it, the 360's default (0x823EB210) only for one it lacks. An earlier note gives `LowSpeedSteerSpeed` a range from 0 over the records; which have 0 is not known |
   | No stick-to-circle remap: half a push asks 0.5 | Gentler, so not the cause | Ported since, with the shaping after it that makes the original's half push far gentler |
   | The stick's along is not passed to the balance (`BikeFooting::stick` is 0) | No wheelies; the wheelie's yaw never runs | Left |
   | Keys ask for full lock at once; the wheel still swings at the record's speed. What the PC game did is Unknown | Sharp on keys if `SteerSpeed` is high | Left |
   | A bike with no `Bike*` fields gets the Scooter's (**Invented**, `BIKE`); one with no `_CarPhysicsV2` at all gets the 360's default steering | The second is sharp | Left; the log line shows either |

   Not the cause, by reading: the AI's sharper car handling (lock 1, no
   loss) is taken off as she takes the wheel.

   Nor is the frame rate. `Physics::drive` works the wheel and the balance
   once a call, for one physics step's time, while `Physics::step_frame`
   can run up to three steps; the 360 works them every substep
   ([physics-frame.md](../physics-frame.md)). A caller that gave a longer
   tick would so turn the bike less (a review measured 75 for 105 deg/s
   with two steps to a call). Play never does: the window runs whole ticks
   of 1/60 s however often it draws (`State::frame`,
   `crates/m2-alpha/src/main.rs`; drawn at 30 fps, two ticks a picture,
   each with its own `drive`), and such a tick is one step
   (`a_tick_of_the_game_is_one_physics_step`). Below 4 pictures a second
   the game slows down instead (`MAX_FRAME`). Left as it is; a change of
   the tick would have to work both in the step.
4. **Likely cause, open.** The mapped rule is sharp by itself on a bike.
   Measured headless on a made-up bike (1.45 m between its wheels, the
   Offroad Motorcycle's balance, springs and engine, default tyres, the
   M151's steering: 0.7 rad, 0.6 rad/s), throttle open, 0.5 s after the push:

   | Stick | From 15 km/h | From 70 km/h | From 100 km/h |
   |---|---|---|---|
   | 0.1 | 31 deg/s | 48 deg/s | 55 deg/s |
   | 0.25 | 72 deg/s | 105 deg/s | 120 deg/s |
   | 1.0 | 108 deg/s | 137 deg/s | 155 deg/s |

   Held for 2 s, a quarter push from 70 km/h ends with the bike sliding
   round at 22 km/h. With `HighSpeedSteerLoss` 0.7, a 0.5 rad lock and 2 rad/s
   instead, 0.1 at 70 km/h turns it 20 deg/s. So the record's values, its
   tyres' `*WheelFrictionSide` and `BikeExtraDampYaw` decide it; none is
   written down for the bikes seen.
5. **Evidence available:** the 360 program and the shipped records (neither
   on the machine that did this), the headless rides above. No log of a ride.
6. **Proposed correction:** none beyond 3 until the log below is read. If
   the rates fit the record's values, read again how 0x8219C118 and
   0x821A08D8 push the axles, which hold no limit in the port either.
7. **Verification:** `a_bikes_turn_follows_the_stick_and_its_record_slow_and_fast`,
   `a_steering_record_keeps_its_zeros_and_its_other_fields`,
   `the_stick_steers_in_proportion_and_a_key_steers_fully`. In play, keep
   the lines that start `bike data:` (the record's values, as she gets on)
   and `bike steer:` (what was asked and by what, speed, wheel angle, turn
   rate, lean and the tick's physics steps, four times a second).
8. **Risk:** the corrected reading serves every wheeled vehicle: one whose
   `LowSpeedSteerSpeed` is 0 now cannot swing its wheels standing still.
