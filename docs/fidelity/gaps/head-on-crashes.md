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
- Off line by 1.8 to 3 m and at an angle, 10 to 32 m/s: 0.04 to 0.79 m (five
  hits, traffic cars).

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
   one is up. Two starts in twelve threw a car 19 m.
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
3. **Head on at 41 m/s or over, both are left out**, until the cars are 12 m
   apart (`HeadOn::Fast`). **Invented**, and against the code read for part 1:
   there the original's wheels don't stand inside the other car either. But it
   threw a car in every hit from 45, and the port's solver does so only in
   some. Part 1 alone took more of those away: the flat nose at 49 m/s,
   throttle held, went from 12 starts of 12 over 1 m to none. To be dropped
   once the solver throws as the original's does.

## Port beside original

Highest rise in metres of either car in the 4 s after they touch. The port's
is, over twelve starts a share of a step apart, how many lift a car over 1 m
and the most. "None" is without the old rule or this change, "old rule" is PR
1797's. The port's cars are held to the original's speed until they touch, and
with the throttle "held" it is held from before the hit, as measured there.
The port's cars are made up and only shaped like the pair.

**Every level hit measured on traffic cars** (port: low sloped nose, 4.7 m,
1050 kg)

| Closing, throttle | Original | None | Old rule | Now |
|---|---|---|---|---|
| 16.4, off | 0.06 | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 17.8, off | 0.11 | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 32.9, off | 0.35 | 1, 1.75 | 0, 0.00 | 0, 0.00 |
| 34.1, off | 0.65 | 0, 0.33 | 0, 0.00 | 0, 0.00 |
| 31.3, held | 0.56 | 4, 1.66 | 0, 0.30 | 0, 0.00 |
| 34.2, held | 0.59 | 8, 2.01 | 1, 1.19 | 0, 0.00 |
| 35.8, held | 0.80 | 6, 1.44 | 1, 1.09 | 0, 0.00 |
| 45.4, off | 14.24 | 2, 1.78 | 0, 0.00 | 2, 1.78 |
| 49.0, off | 4.10 | 3, 1.97 | 0, 0.00 | 3, 1.97 |
| 68.7, off | 22.32 | 6, 2.53 | 0, 0.00 | 6, 2.53 |
| 68.9, off | 25.82 | 6, 2.58 | 0, 0.00 | 6, 2.58 |
| 69.1, off | 9.69 | 7, 2.98 | 0, 0.21 | 7, 2.98 |

**The same off line**: the port's cars meet at the angle, courses and place
each hit was measured at (8 to 53 degrees off straight at each other).

| Closing, off line, throttle | Original | None | Old rule | Now |
|---|---|---|---|---|
| 9.8, 2.05 m, off | 0.04 | 0, 0.96 | 0, 0.96 | 0, 0.00 |
| 22.0, 1.92 m, off | 0.15 | 5, 2.39 | 0, 0.00 | 0, 0.00 |
| 31.6, 1.77 m, off | 0.21 | 0, 0.01 | 0, 0.01 | 0, 0.01 |
| 31.5, 2.84 m, off | 0.33 | 4, 2.56 | 0, 0.01 | 0, 0.01 |
| 31.0, 2.96 m, held | 0.79 | 3, 1.93 | 0, 0.72 | 0, 0.00 |

**Jeeps** (port: flat nose, 3.9 m, 1000 kg). In the original's two hits
with a nose up, that jeep had only one wheel on the ground.

| Closing, throttle | Original | None | Old rule | Now |
|---|---|---|---|---|
| 20.3, off | 0.09 | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 24.8, off | 2.38 | 0, 0.01 | 0, 0.01 | 0, 0.01 |
| 34.3, off | 0.11 | 0, 0.04 | 0, 0.14 | 0, 0.01 |
| 35.1, off | 0.10 | 0, 0.10 | 0, 0.15 | 0, 0.09 |
| 36.5, held | 0.09 | 9, 2.20 | 1, 1.85 | 0, 0.32 |
| 36.0, held, one nose 8 up | 4.65 | 8, 2.09 | 12, 1.66 | 4, 1.77 |
| 35.3, off, one nose 16 up | 13.66 | 12, 9.73 | 12, 3.55 | 12, 9.73 |

**Speeds not measured on that pair**, square: no original to compare with.

| Port's car, closing | Throttle | None | Old rule | Now |
|---|---|---|---|---|
| Low nose, 18 | held | 2, 1.29 | 2, 1.29 | 0, 0.00 |
| Low nose, 45 | held | 4, 1.92 | 0, 0.01 | 4, 1.92 |
| Low nose, 49 | held | 6, 2.71 | 0, 0.18 | 6, 2.71 |
| Low nose, 69 | held | 10, 3.43 | 0, 0.22 | 10, 3.43 |
| Flat nose, 18 | held | 5, 2.41 | 5, 2.41 | 0, 0.08 |
| Flat nose, 45 | off | 0, 0.19 | 0, 0.29 | 0, 0.19 |
| Flat nose, 45 | held | 9, 2.41 | 1, 1.23 | 9, 2.41 |
| Flat nose, 49 | off | 2, 2.56 | 0, 0.37 | 2, 2.56 |
| Flat nose, 49 | held | 12, 2.39 | 1, 2.06 | 12, 2.39 |
| Flat nose, 69 | off | 0, 0.44 | 0, 0.69 | 0, 0.44 |
| Flat nose, 69 | held | 7, 2.78 | 2, 2.61 | 7, 2.78 |

**One hull sloped from bonnet to roof** (4.4 m, 1400 kg), the port's worst: no
pair of the original's stands beside it.

| Closing | Throttle | None | Old rule | Now |
|---|---|---|---|---|
| 18 | off | 0, 0.00 | 0, 0.00 | 0, 0.00 |
| 18 | held | 0, 0.98 | 0, 0.98 | 0, 0.00 |
| 35 | off | 2, 19.25 | 0, 0.00 | 0, 0.00 |
| 35 | held | 2, 19.81 | 0, 0.82 | 0, 0.00 |
| 45 | off | 4, 25.93 | 0, 0.00 | 4, 25.93 |
| 45 | held | 5, 28.16 | 1, 1.25 | 5, 28.16 |
| 49 | off | 4, 15.71 | 0, 0.00 | 4, 15.71 |
| 49 | held | 7, 26.72 | 0, 0.00 | 7, 26.72 |
| 69 | off | 6, 31.37 | 0, 0.01 | 6, 31.37 |
| 69 | held | 8, 32.00 | 0, 0.01 | 8, 32.00 |

**Other cases, port only.** Square but 0.4, 0.9 and 1.6 m off line at 18 to 37
m/s nothing rises over 0.44 m. From 45 m/s every head-on run, square, off line
or with a nose up, is the same with the change as without. So is, at 35, a
coasting hit with a nose up, one into a parked car's nose or tail, and one into
a slower car from behind. Into a parked car's side the wheels (part 1)
lower the highest rise or leave it: the flat nose's falls from 1.95 to 0.01 m at
37 and from 2.11 to 0.47 m at 69, but stays 0.66 m at 41, and the sloped hull's
stays the same at every speed. A car on a ridge beside an oncoming one drives as
before; alone, no part can act.

## Where the numbers still differ

- **From 45 m/s the port throws too seldom and not high enough.** The low
  nose, coasting, goes over 1 m in 2 to 7 of 12 starts and never over 3 m,
  against every hit and 4 to 26 m. The flat nose does so in 0 to 2 starts. Neither
  is new: these runs are the same without the change.
- **Some of the port's rises there are for the wrong reason**, the wheels' push
  that part 3 leaves in.
- **Low hits are flatter than the original's**: 0.00 to 0.09 m coasting,
  against up to 0.65, and 0.00 to 0.32 held, against up to 0.80.
- **The one climb at 24.8 m/s isn't reproduced.** Not known if it is common.
- **A jeep with its nose 8 degrees up at 36.0, held**, rises less often than
  before (4 starts, not 8) and less high than the original's 4.65 m (1.77,
  before 2.09). What went is the wheels' push.
- **Not compared**: the original's cars still settling on their springs; how
  far the cars spin, slide or bounce back; small sideways and angle errors of
  the hits called square (up to 0.64 m).
- **A car with no engine record** gets the 360 code's default engine, four
  times as strong in first gear as the one AI drivers get. Two such cars with
  the throttles held still shove each other up: at 18 to 37 m/s closing 1 to 8
  of 12 starts rise over 1 m, the most 2.7 m. Coasting none does. No test
  covers this; it was measured by itself. The game's own cars are taken to
  have records; not checked for all.

## Still open

- Read the solver: what of the original's hits decides between 37 and 45 m/s,
  and why it throws from 45 every time. Or record more there, jeeps from 45,
  and parked cars.
- The 360 also caps a car's body at 132 m/s and three pi rad/s (0x8216A400);
  the port caps only loose pieces. Tried here: it changes no rise, so it is
  left out.
- A long shove with both throttles held wasn't recorded in the original.
- Tanks, boats and helicopters are left out of the rule; tanks do get the
  wheels' part.

## Tests

`crates/m2-engine/src/physics/head_on_tests.rs`, made-up cars only, each hit
checked to meet at the speed asked for:

- 18, 25, 35 and 37 m/s, throttle off and held, and the original's five hits
  off line: under 1 m.
- 45, 49 and 69 m/s, off, held and 0.9 m off line, all three cars: the same
  rises as without the change, to the last bit, and the low nose over 1 m in
  each.
- Noses up, rams, a ridge, what counts as a head-on, a wheel inside another
  car, and the closing speed felt as damage.

The ignored test `table` prints the "None" and "Now" columns.

## Play check

Drive a jeep head on into an oncoming jeep at a moderate speed (each about 60
km/h) and at full speed, each once letting go of the throttle at the hit and
once holding it. At the moderate speed neither car should leave the ground by
more than a small hop. At full speed a throw is right. Then ram a parked car
and take a ramp: both should feel as before.
