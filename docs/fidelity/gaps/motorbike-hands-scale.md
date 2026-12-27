# A Chopper rider's hands and bars moved less than the original's (animation discrepancy, P2)

Refs issue 1758. Seen 2026-12-26 in pictures of the Chopper beside the original
in Xenia: on a full push the lean matched, the hands and handlebars moved much
less in ours. This follows [motorbike-handlebars.md](motorbike-handlebars.md)
(which way they turn) and [player-aboard-steering.md](player-aboard-steering.md)
(how the front wheel turns).

**Cause:** the original draws a front wheel at an angle of its own (+0x84), not
at the one it steers by (+0x90). At speed the drawn one goes further. Ours drew
the one it steers by. Now a motorbike's hands, bars and front wheel go by the
drawn one. In ours nothing steers by it.

## Original

| What | Source | Level |
|---|---|---|
| Each wheel step ends by moving the wheel's +0x84 towards lock x (angle / limit), the limit being the lock less its loss at that speed. No limit: towards 0 | 0x821A0330 to 0x821A0368, the end of the steering at 0x821A020C | Recovered code |
| It goes 5 x the step's seconds of the way left, at most all of it | the same; the 5 at 0x820BAF84 | Recovered code |
| So it ends at the wheel's angle x 1 / (1 - loss x speed / top speed), the loss being `HighSpeedSteerLoss`, x its braking or coasting factor off the throttle | follows from the first row | Recovered code |
| The driver's seat takes the +0x84 of the car's first wheel that steers, for an animation set of class A14A4912 | 0x822A6538 | Recovered code |
| It holds the seat's `SteerSweep` clip at (that + 45°) / 90°, held to 45° either way | 0x8229BC50 | Recovered code |
| The bones take the same +0x84, sign turned: for each wheel one node is placed, one turned by it if the wheel steers, one spun | `CarPhysTrack` update 0x824157E0, apply 0x82415908 | Recovered code; the sign turn also seen in Xenia |
| Which axis that node turns about | the apply is partly unreadable in our listing | Unknown |
| What reads `SteerMaxVisualAngle` (`_CarPhysicsV2` +0x008) | nothing in the chain above | Unknown |

Measured in Xenia, 2026-12-26, one Chopper in one place, 7 rides and 4 standing
pushes: the standing push ends at 40.0° both ways, the 0.7 rad lock. The older
"27.0" and "20.5" were degrees of this drawn angle.

**The code explains the measurement.** Two things the recordings left open:

- *Why it goes past the wheel's angle at speed:* the division by the limit. The
  Chopper's loss is 0.73 and its top speed 110 km/h.
- *Which object the seat reads:* the front wheel itself (0x822A6538).

| Speed, km/h | Worked out from the recordings | By the code, mid band, throttle open |
|---|---|---|
| standing | 1 | 1 |
| 25 to 30 | 1.17 | 1.22 |
| 35 to 40 | 1.31 | 1.33 |
| 40 to 45 | 1.38 | 1.39 |
| 55 to 60 | 1.54 | 1.62 |
| 60 to 65 | 1.70 | 1.71 |
| 65 to 70 | 1.76 | 1.81 |

The recordings' "about 9 percent a step" is 8.3 at a step of 1/60 s; theirs ran
near 50 a second. Fed the original's recorded wheel angle, speed and times, the
rule gives every recorded most within 0.5° and is within 1.8° throughout
(worked out beside the repository, as the recordings are not in it).

## Ours

- `Handling::steer_drawn` (`crates/m2-engine/src/tuning.rs`): the rule. Worked
  each time a vehicle is driven, after its steering, whose value it only reads.
- `wheels_drawn` and `hands_at` (`crates/m2-alpha/src/bars.rs`): a motorbike's
  front wheel, with the fork and bars on it, is drawn at it and her clip held by
  it. The direction is as before.
- `bike hands:` in the log now tells the wheel's angle and the drawn one.

Port beside original, a full push, most angle in degrees. "Before" is the
wheel's own angle, which hands and bars went by:

| Speed, push to letting go, km/h | Push, s | Way | Original | Ours before | Ours now | Off |
|---|---|---|---|---|---|---|
| standing | 7.0 | right | 40.0 | 40.0 | 40.0 | 0.0 |
| standing | 7.0 | left | 40.0 | 40.0 | 40.0 | 0.0 |
| 22 to 42 | 1.22 | left | 25.7 | 20.9 | 26.1 | +0.4 |
| 22 to 40 | 1.28 | right | 28.0 | 21.7 | 26.6 | -1.4 |
| 29 to 45 | 0.95 | right | 24.0 | 17.4 | 21.2 | -2.8 |
| 56 to 63 | 0.93 | left | 23.1 | 13.8 | 20.4 | -2.7 |
| 55 to 65 | 0.93 | left | 23.1 | 13.6 | 20.6 | -2.5 |
| 52 to 65 | 1.23 | right | 25.3 | 16.3 | 25.8 | +0.5 |
| 56 to 63 | 0.91 | right | 19.3 | 13.6 | 20.1 | +0.8 |

Over time, the first of each:

| | 0.5 s | 1 s | 2 s | 4 s | let go 0.25 s | 0.5 s | 1 s |
|---|---|---|---|---|---|---|---|
| standing, original | 13.3 | 23.0 | 33.2 | 39.0 | 27.8 | 15.8 | 4.0 |
| standing, ours | 10.1 | 20.7 | 32.3 | 38.8 | 30.1 | 17.1 | 4.3 |
| 22 to 42, original | 10.7 | 22.1 | | | 19.4 | 11.2 | 2.9 |
| 22 to 42, ours | 10.3 | 21.7 | | | 21.1 | 12.5 | 3.3 |

Ours is worked with the speed rising evenly through the push and then through
the original's speeds 0.25, 0.5 and 1 s after letting go, throttle open. Those
rose from about 21 km/h (42 to 55 in the ride above) and fell in three of the
four from about 50 (63 to 44 half a second on, for one).

The original's let go is timed midway between the last row recorded pushed and
the first not, 14 to 32 ms apart. So its angles after it are uncertain by up to
1.0° either way: counted from the first row not pushed they are up to 1.0° less.

**Tolerance the tests hold:** the most within 0.2° standing and 3° riding, each
moment within 4.5°. The same at 30, 60 and 144 frames a second: play runs in
ticks of 1/60 s however often it draws.

**What is left** is the wheel's own angle: the rule fed the original's wheel is
within 0.5°. Ours swings a little differently, which is steering and not changed
here. One known part: the original's stick is followed over some steps first
(measured, about 10% of the way each), which the port does not do.

## Where it still differs

- **Every car in the original is drawn so,** its driver's hands too where the
  class sweeps. Ours does it for motorbikes only (two drawn wheels), to leave
  other vehicles as they were. The Sidecar Motorcycle, with four, is left out.
- **Speeds with no factor worked out from the recordings:** between standing
  and 25 km/h, 30 to 35, 45 to 55, and over 70. No push was recorded at all
  between standing and about 21, or over 70. The rule there is the code's; that
  ours agrees with the original there is **inferred**. So it is on other bikes'
  records, and braking and coasting, which were not compared.
- The axis. Ours turns the fork about the vertical through the axle. Whether the
  original's is raked, which would also change how far the bars look to tip, is
  not known. A picture from behind could still differ for that reason.
- Other people's bikes: their bars go by it too, as the original's bone track
  does for any driver. They sit in `Idle` as before.

## Coverage

**Ported:** the drawn front wheel and hands of motorbikes (other cars still go
by the wheel's own angle). Main 360 entry point: drawn front wheel 0x821A0368.
This is part of the system "Vehicle drive (cars, tanks)" in
[coverage.md](../../coverage.md). It is listed here and not in that row.

## Verification

`a_front_wheel_is_drawn_past_its_angle_at_speed` (the factors above, within 6%),
`standing_her_hands_and_the_bars_turn_as_the_originals`,
`riding_her_hands_and_the_bars_turn_as_the_originals`,
`a_car_is_drawn_by_its_wheels_own_angle`,
`the_bars_and_her_hands_turn_with_the_front_wheel`. All headless, on a made-up
bike with the Chopper's steering record and a made-up clip: nothing here has
been seen in play.

**Play check:** on the Chopper, turn left and right standing still, slowly (about
20 km/h) and fast (about 50), and watch hands and bars: together, the way the
bike turns, further than before when riding. Then the same on a sport bike. Keep
the lines starting `bike data:` and `bike hands:`.
