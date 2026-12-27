# Cars thrown by a head-on crash (Functional bug, P2)

Refs #1543. Reported from play: a jeep hit head-on at about 35 m/s flew over
palm height. Replaces the notes of draft PRs 1673 and 1797, and the rule in
1797, which was invented before anything was measured. **Not yet seen in the
game**: every port figure here is headless, on made-up cars.

## The original

**Measured** (Xenia, 2026-12-26; pairs of jeeps and of traffic cars on level
ground, mostly 1/60 s a step). Closing speed at contact and the highest
either car rose:

- Up to 37 m/s, level: 0.06 to 0.80 m, throttles held after the hit or not.
  One of these hits stands out: jeeps at 24.8 rose 2.38 m, one climbing the
  other and rolling on its side.
- From 45 m/s: thrown every time, 4 to 26 m (five hits, all traffic cars).
- Not level: jeeps with one nose 8 and 16 degrees up rose 4.65 and 13.66 m at
  35 to 36 m/s. Traffic cars still settling on their springs at 34 to 35 rose
  0.02 to 2.77 m.
- 1.8 to 3 m off line, 10 to 32 m/s: 0.04 to 0.79 m.

**Unknown**: anything between 37 and 45 m/s, so also whether there is a
threshold; jeeps at 45 and above; rams of parked cars; how often a speed
throws (most have one to three hits).

**From the 360 code:**

- A wheel's ray (0x8219F2D0) is cast against the objects round the car,
  through a list made with collision layer 26 (0x82184858). That layer meets
  8, 9 and 11, a car's own layers (table 0x82164A58), so a wheel can stand on
  another car.
- The cast against a convex hull (0x8260B550, in that shape's table
  0x82050634) goes over the hull's planes and only takes a hit where the ray
  comes in from outside. One that starts inside every plane is no hit. A few
  vector instructions of it can't be read in our listing, and the start value
  of its hit share (0x82003D3C) is inferred to be below 0 from the test at
  the end.
- Car bodies are made (0x8216BC08, 0x8216A290) with bounce 0 and a collision
  quality that, for two of them, is taken to mean no continuous collision:
  they can be well into each other when first found (Inferred).

What in its solver keeps a level hit down at 37 and not at 45 is **not read**.

## The port, before

Two causes, both established in the port:

1. **The throw.** Cars closing at 35 m/s come 0.6 m nearer a step. Once the
   hulls are about 0.45 m into each other, the shortest way out of a sloped
   one is up. One start in twelve threw a car 19 m.
2. **The climb with the throttles held.** The cars bounce apart, turned, come
   back slowly and slide along each other. A wheel's ray then started inside
   the other car's side. Rapier calls that a hit at 0 m, so the spring read as
   pressed right up and pushed the car 2 to 3 m up, with no hull touching.

## The change (`crates/m2-engine/src/physics.rs`)

1. **`hulls_around_wheels`: a wheel doesn't stand on another vehicle's hull
   its ray starts inside.** Source: 0x8260B550, above. **Approximated**: the
   hull is left out for all of that car's wheels in the step, not only the one
   inside it, and only vehicles' hulls are, where the original's cast treats
   every convex hull so.
2. **`Physics::watch_head_ons`: two level cars meeting head on push each other
   level**, until they are 12 m apart. **Invented**, fitted to the measured
   heights. It holds for wheeled cars both over 5 m/s, within 45 degrees of
   straight at each other, closing under 41 m/s, within 5 degrees of each
   other's level and all wheels down. 41 is only the middle of the unknown 37
   to 45. The other limits are invented too, to leave alone what was not
   measured.

The two are apart: the wheels are right by the code at any speed and for any
hit, the rule stands in for a solver difference that isn't known.

## Port beside original

Highest rise, metres. The original's is each hit measured near that speed. The
port's is, over twelve starts a share of a step apart, how many lift a car
over 1 m and the most. "None" is without the old rule or this change, "old
rule" is PR 1797's. Port speeds are as sent, some 10 m before the cars meet.
The port's cars are made up and only shaped like the pair.

**Traffic cars (port: low sloped nose, 4.7 m, 1050 kg)**

| Closing, throttle | Original | None | Old rule | Now |
|---|---|---|---|---|
| 18, off | 0.06 (16.4), 0.11 (17.8) | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 18, held | not measured | 6, 2.02 | 0, 0.00 | 0, 0.00 |
| 35, off | 0.35 (32.9), 0.65 (34.1) | 1, 1.77 | 0, 0.00 | 0, 0.00 |
| 35, held | 0.56 (31.3), 0.59 (34.2), 0.80 (35.8) | 10, 2.11 | 1, 1.14 | 0, 0.00 |
| 45, off | 14.24 (45.4) | 2, 1.81 | 0, 0.01 | 2, 1.81 |
| 49, off | 4.10 (49.0) | 2, 1.64 | 0, 0.00 | 3, 1.64 |
| 49, held | not measured | 7, 2.99 | 1, 1.01 | 3, 2.99 |
| 69, off | 9.69, 22.32, 25.82 | 6, 2.92 | 0, 0.22 | 5, 2.56 |
| 69, held | not measured | 8, 3.30 | 0, 0.22 | 3, 3.30 |

**Jeeps (port: flat nose, 3.9 m, 1000 kg)**

| Closing, throttle | Original | None | Old rule | Now |
|---|---|---|---|---|
| 18, off | 0.09 (20.3) | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 18, held | not measured | 7, 2.93 | 0, 0.23 | 0, 0.00 |
| 25, off | 2.38 (24.8) | 0, 0.02 | 0, 0.00 | 0, 0.01 |
| 35, off | 0.10 (35.1), 0.11 (34.3) | 0, 0.09 | 0, 0.14 | 0, 0.07 |
| 35 to 37, held | 0.09 (36.5) | 10, 3.09 | 1, 2.40 (at 35) | 0, 0.47 |
| 49, off | not measured | 1, 2.38 | 0, 0.35 | 1, 1.78 |
| 69, off | not measured | 1, 1.25 | 0, 0.86 | 0, 0.89 |
| 35, one nose 8 up | 4.65 (36.0) | 3, 1.71 | 12, 1.52 | 3, 1.71 |
| 35, one nose 16 up | 13.66 (35.3) | 12, 9.59 | 12, 3.47 | 12, 9.59 |

**One hull sloped from bonnet to roof (4.4 m, 1400 kg), the port's worst**; no
pair of the original's stands beside it.

| Closing, throttle | None | Old rule | Now |
|---|---|---|---|
| 18, off / held | 0, 0.00 / 0, 0.74 | 0, 0.00 / 0, 0.00 | 0, 0.00 / 0, 0.00 |
| 35, off / held | 1, 18.81 / 2, 17.00 | 0, 0.00 / 0, 0.82 | 0, 0.00 / 0, 0.00 |
| 49, off / held | 4, 27.23 / 7, 26.68 | 0, 0.09 / 0, 0.00 | 4, 29.72 / 5, 30.00 |
| 69, off / held | 6, 31.68 / 6, 32.02 | 0, 0.00 / 0, 0.00 | 6, 39.37 / 6, 43.83 |

**Also run:** off line by 0.4, 0.9 and 1.6 m at 18 to 37 m/s nothing rises
over 0.42 m (up to 11.9 before). Coasting hits with a nose up at
35, into a parked car's nose or tail, and into a slower car from behind are the
same to the last bit. Into a parked car's side the highest at 37 falls from
1.86 to 0.32 m, by the wheels. A car on a ridge beside an oncoming one drives
as before; alone, neither part can act.

## Where the numbers still differ

- **From 45 m/s the port throws too seldom, and shaped like the original's
  cars not high enough**: 2 to 5 of 12 starts and up to 3 m for the low nose,
  against every hit and 4 to 26 m. The flat nose hardly throws at all. This
  was so without any rule; the change neither causes nor cures it. Some rises
  of 1 to 3 m there were the wheels' false push, and are gone.
- **Low hits are flatter than the original's**: 0.00 to 0.09 m coasting,
  against up to 0.65.
- **The one climb at 24.8 m/s isn't reproduced.** Not known if it is common.
- **The original's cars still settling on their springs** weren't compared.
- **A car with no engine record** gets the 360 code's default engine, four
  times as strong in first gear as the one AI drivers get. Two such cars held
  nose to nose still shove each other up: up to 2.7 m at 18 to 37 m/s. The
  game's own cars are taken to have records; not checked for all.

## Still open

- Read the solver: what of the original's hits decides between 37 and 45 m/s.
  Or record more there, jeeps from 45, and parked cars.
- The 360 also caps a car's body at 132 m/s and three pi rad/s (0x8216A400);
  the port caps only loose pieces. Tried here: it changes no rise, so it is
  left out.
- A long shove with both throttles held wasn't recorded in the original.
- Tanks, boats and helicopters are left out of the rule; tanks do get the
  wheels' part.

## Tests

`crates/m2-engine/src/physics/head_on_tests.rs`, made-up cars only: 18, 25, 35
and 37 m/s coasting and held under 1 m, 49 and 69 coasting and held still
throw, off line, noses up, rams, a ridge, what counts as a head-on, the wheel
inside another car, and the closing speed felt as damage. The ignored test
`table` prints the "None" and "Now" columns.

## Play check

Drive a jeep head on into an oncoming jeep at a moderate speed (each about 60
km/h) and at full speed, each once letting go of the throttle at the hit and
once holding it. At the moderate speed neither car should leave the ground by
more than a small hop. At full speed a throw is right. Then ram a parked car
and take a ramp: both should feel as before.
