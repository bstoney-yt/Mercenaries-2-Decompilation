# Why cars stood at the city junction in OilCon002: steering, turns, lanes

Refs #1755 and #1741. Follows
[traffic-one-way-roads.md](traffic-one-way-roads.md) and
[oilcon002-armoured-trucks.md](oilcon002-armoured-trucks.md). Evidence levels
are those of [README.md](../README.md). "Read" means read in the 360 program
on 2026-12-27 and 28 for this step.

Class: Functional bug. Priority: P1. **The jam is not cleared.** The turns and
lanes in metres (f91e395e) were measured in the game, scene traffic-city:

| | Original | Port, first report | Port, second report |
|---|---|---|---|
| Cars crossing the junction, a minute | 4.62 | 1.62 | 1.35 |
| Time standing still | 32.12 % | 67.7 % | 64.87 % |

Reports of the comparison service: 20261228-050001-traffic-pr1843 and
20261228-053938-traffic-f91e395e. Both are marked **provisional**: the machine's
load was not controlled, and they are not to be used to compare two commits.
What came after f91e395e, the way [along the road](#two-wide-cars-nose-to-nose),
is **not measured in the game yet**.

## What was measured in the game

The junction at (2609, 1490), 150 s a ride, the original in Xenia against the
port with the one-way roads and the lane choice, but **without** the steering
fix below:

| | Original | Port |
|---|---|---|
| Cars crossing the junction, a minute | 4.6 | 0.2 |
| Time standing still | 32 % | 90 % |
| Speed while moving | 26 km/h | 9 km/h |
| Different cars seen in 148 s | 39 | 6 |

The runs kept no log, so why each car stood there is not on record.

## The causes, shown in a model

The port's own driving code and physics on the disc's own roads **and
buildings** round the junction, each step of the work put back in turn. 48 runs
of 150 s each, after 300 s to settle:

| | Time standing | Speed while moving | Crossings a minute |
|---|---|---|---|
| Steering as it was: every car's inputs cleared each tick | 92.2 % | 12 km/h | 0.03 |
| Steering kept (`game.rs` `clear_undriven`) | 57.6 % | 31 km/h | 0.7 |
| ... and turns laid through the junction | 30.3 % | 32 km/h | 1.3 |
| ... or lanes in metres | 37.4 % | 31 km/h | 1.1 |
| ... and both | 10.4 % | 32 km/h | 1.6 |

1. **Cars could not steer.** The front wheels only ever got one tick's swing
   ([why the trucks stood](oilcon002-armoured-trucks.md#why-they-still-stood)).
   With that the model comes out close to the game's 90 % and 9 km/h. An
   earlier model of this junction gave 3 % because it called the driving code
   without the clearing, and had no buildings.
2. **They cut straight across a junction.** The port aimed from the end of one
   road at the start of the next. At the plaza west of the junction (record
   0xd6d69, its roads' ends 62 to 75 m from its middle) that line runs through
   the plants of its island. There a car's look ahead met a plant and it
   stood for good, with others behind it.
3. **Their lanes lay too far out**: 4.33 m from the line of a 26 m road where
   the original has 4, and 7.4 and 14.6 m on a four-lane road where it has
   5.75 and 13.25. (The original's cars were measured at 3.3 m on average.)

**What the model leaves out:** people, slopes (the ground is flat), loose
things knocked about, real car bodies (a box of a car's size) and the player.
It puts cars out in its own way, takes a breakable plant or lamp away when a
car touches it, and takes for granted which of the city's layers are in. Its
figures tell the steps apart; they do not foretell the game's. The program that
made them is not in the repository, since it runs on data taken from the disc:
nobody can run it again from here. The tests below stand without it.

## The original, and ours

| | The original | Level and source | Ours now |
|---|---|---|---|
| The way through a junction | Points laid from its lane's end to its lane's start on the next road. Straight on (cosine over 0.8): at a quarter, half and three quarters. Left by more than 30 degrees: past the junction's middle, in the one lane and then the other. Else: to three quarters of the way to the corner the lanes make, then 5 m past it. No points where the two roads' ends are under 1 m apart, or the lanes' ends under the square root of 5 m | Recovered code, read: 0x822E4D48, called from 0x822C0958 | The same (`road_driver.rs` `turn_path`). Its fourth case, turning back onto the same road, is left out: the port's cars make no such turn there |
| How it drives them | Its path follower, over the turn and on along its lane to the next road's end, all one list of points: the road's every 15 m, the steps' number rounded down, 5 at least, after a turn from 5 m in (a tenth of the road if less). The road's points lie 0.5 m to the right of the lane's middle, a turn's do not | Recovered code, read: 0x822C0958, 0x822C1240, 0x822E55A0, which rounds with 0x8285D5F0 and takes the 0.5 from 0x820D9EDC; the turn's are 0x822E4D48's; the follower is 0x822E2770 | The same, through the junction and [along the road](#two-wide-cars-nose-to-nose). **The port's own:** straight lines between the points for the original's curves, one more point at the road's end, in the lane's middle where the turn's points begin, and within a turn it lets go of each point within 6 m or once past it. **Invented:** see [coming out wide](#coming-out-of-a-turn-wide) |
| How closely it keeps to them | Its reach shortens only by how far it is outside its lane: half the lane's strip is taken off its distance from the line first | Recovered code, read: 0x822E5308 gives the half-width, 0x822E4BF8 and 0x822E49D0 store it with each point (+0x20), 0x822E2770 takes it off | The same (`Follower::update_in_lane`). A patrol's or a found way's points have none here: what the original gives those is not traced |
| Changing lanes | Out of the lane it wants (the mind's +0x70F bit 0x20 set): its way starts where it is, then a metre on as it heads, both with a half-width of 15 m, and is in the other lane only its speed's metres and 10 more further along. Back into the lane it wants (the bit cleared): straight from its own place along the road, no lead-in | Recovered code, read: 0x822AA748 sets and clears the bit and drops the old way, 0x822C0958 lays the new one | The same (`roads.rs` `Along::leaving`). Not ported: laying the way anew while held up in the lane it wants (0x822AA9B0) |
| When it is past a point of its road, and on to its next road | It ticks off no points: it goes by how far along its road it is. It is on its next road once that is 1.5 m from the end, how far it is to the side not asked | Recovered code, read: 0x822B9A30 (+0x18), 0x822BA6D8, 0x822BAB20 | **The port's own, inferred:** a point counts as reached within 6 m, or once the follower has the car level with it, however far to the side. The same at the road's end, where it turns off. Without the second a wide car that missed a point by more would be held to it: `wide_cars_get_past_each_other_after_a_turn` then fails |
| Where a lane lies | Its strips' widths in metres from the road's line, one after the other; a median half to each side | Recovered code, read: 0x8223E508, 0x822E5308. Recovered data: `LaneData` | The same for lanes of traffic. The strip's own offset, 0 on all but one record, is not read. People's walkways still share out the road's width |
| What stops the look ahead | An overlap with a box 0.6 by 1 by 3 m, for the layers in the mask 0x0220350C: people, vehicles and anything else whose bodies' masses sum to 0 (one with any fixed body gives 0) or over 100 kg | Recovered code, read: 0x822B8C68, 0x822E3558, 0x82182418 | Unchanged: it stops for anything but the ground. For the plants both agree: they have a fixed body |

8 roads of the disc have a first strip of traffic and no direction. The
original lays that strip across the line for both ways; ours lays it out from
the line, to the right (the port's own).

### Coming out of a turn wide

**Invented**, with no source in the original. Once all the points of its turn
are behind a car, it counts as on its new road as soon as it is between that
road's ends and within half its width of the line. It then goes on to the road's
second point, even if it passed the first more than 6 m to the side. The
original has no need of this: its follower goes on along the road's own points.

Without it such a car backs up its new road to reach the first point. In the
model the time standing is 12.5 % without it and 10.4 % with it.

### Two wide cars nose to nose

With cars the size of a tank, the junction test jammed for good in some courses
with the turns laid and in none without. **Why (seen in the test's log):** each
jam was two of them nose to nose on the 8 m two-way road, just after a turn. A
car let go of its turn within 6 m of its new road's first point and then headed
straight for the road's next point, here 80 m on. One that came out wide so
crossed the other way's lane slantwise all the way there. The original has
nothing like that: its follower goes on in the lane.

**Now** the follower goes on along the road, laid as the original lays it (table
above). Runs that jam, of 40 courses each, at the test's end:

| | Before | Along the road, points in the lane's middle | Now: points 0.5 m to the right, steps rounded down |
|---|---|---|---|
| Tank-sized cars, after 2 minutes | 5 to 7 | 1 | 3 |
| Tank-sized cars, after 4 minutes | 9 | 3 | 4 |
| Car-sized cars, after 2 minutes | 0 | 0 | 0 |

The middle column is an earlier step of this work, which had both of those
wrong. The last is a jam or two more, kept because the original lays its points
so. Whether that is chance or the half metre is **Unknown**.

"Before" was counted twice, with slightly different code for the points of a
turn; the courses are that easily changed. A run counts as jammed when a car
went under 30 m in its last 30 s. **Both parts are needed:** the road followed
without the lane's half-width jams 26 of 40 with car-sized cars (counted at the
middle column's step, not again since).

Also counted at that step and not again since: on a made-up town of 3 by 3
junctions, its roads bent and 8 to 16 m wide, with
18 cars, 12 runs of 4 minutes each:

| | Standing, before | Standing, at that step |
|---|---|---|
| All car-sized | 1.0 % | 0.4 % |
| 5 of them tank-sized | 16.1 % | 6.8 % |

All these roads have one lane each way, so no car changed lanes in them.

That town is not in the repository. It has no buildings, people or slopes and is
not the city: it says the change is no worse there, not what the game will do.

## Still open

- **Two wide cars can still block each other** in the mouth of a small junction
  (4 of 40 above; the 3 of the step before were all within 6 m of a road's end).
  Nothing here ends that.
  The original's search for a way round what its follower's ray meets
  (0x822BED80) is **not** the missing piece: the ray is only cast while the top
  byte of the mind's +0x14 is 0. **Inferred:** that is someone on foot, since the
  boats' tasks test the same byte for 4 and a person's stance is only worked out
  where it is 0. Two leads, not read through: the road driver's way back to its
  road (0x822ABC90), and tanks having a road task of their own (0x822B78D8),
  slower than a car's. In the model above the cars left standing are nearly all
  at that plaza.
- **Loose things under 100 kg** stop the port's cars and not the original's.
  Whether any lie in these lanes is not known: along every driven lane within
  200 m of the junction no fixed object of the disc's lies in the look ahead
  of a car that keeps to its lane (3,593 places looked at).
- Which turn is picked, stop lines and lights are as
  [before](traffic-one-way-roads.md#still-not-as-the-original).

## The armoured trucks

Measured with the steering fix: trucks 2 and 3 stand 11 % of 2 minutes and
truck 4 29 % of its 44 s, the original's at most 0.6 %. **The jam's causes above
are not shown to explain it, and nothing here is a fix for it.**

- The trucks do not use the road traffic's code: no look ahead, no turn
  points, no lanes. They follow their own paths and drive on whatever is in
  the way.
- In a model (the port's patrol code, the four paths of the disc, a box 2.5 by
  6.4 m, flat ground, the disc's buildings within 80 m of each path) each stands
  0.1 % of 2 minutes and covers 851 to 865 m. The streets and buildings do not
  stop them. Other vehicles, people, slopes and their real bodies are not in it.
- **Measured since, provisional:** 12 to 31 s late from report to report. Why is
  **Unknown**: [the late start](oilcon002-armoured-trucks.md#the-late-start).
- **Inferred, from the report's averages:** 11.0 % and 10.7 % of 120 s and
  29.1 % of 44 s are 13.2, 12.8 and 12.8 s, and their spread between runs is 6.1,
  6.3 and 6.3 s. The same time for all three, whatever the length watched, looks
  like **one late start** of some 13 s in each run, not stops on the way. What
  they would be late for is **Unknown**: each truck's model is read from the
  install once its layer is in, and how long that takes was logged nowhere.

New log lines to settle it:

- `mission vehicle 0x...: its model read N s after it was asked for`
- `traffic 0x...: has stood 5 s on its patrol at (...)`: with what is just before
  it, or that it is held (asleep, or no ground under it yet)

Missing: a run of the scene trucks-oilcon002 on this change **that keeps its
log**, to set beside the lines `mission vehicle 0x...` and `traffic 0x...:
follows its path`.

## Checks

On made-up roads. Each was run without its change, and failed:

- `a_car_turns_by_the_junctions_middle`,
  `a_car_leaves_its_turn_in_its_lane`,
  `a_car_wide_of_its_lane_after_a_turn_is_on_its_road`,
  `a_turn_at_a_sharp_corner_is_not_dropped_as_it_is_laid`,
  `traffic_at_a_junction_of_one_way_roads_keeps_moving` (now with cars of a
  car's size, not a tank's, and 8 random courses for 3; it still fails with
  one-way roads driven both ways),
  `traffic_drives_the_lanes_the_data_gives_and_not_the_sidewalks`
  (`m2-alpha` `roads.rs`)
- `lanes_lie_in_metres_and_walkways_share_out_the_road` (`m2-engine`
  `population.rs`), `a_turn_is_laid_through_the_junction` (`m2-engine`
  `road_driver.rs`; new code, so nothing to fail before),
  `the_log_names_what_a_truck_on_its_patrol_stands_against` (`m2-alpha`
  `traffic.rs`; a new line)

For [wide cars](#two-wide-cars-nose-to-nose), each failing without its part:

- `a_car_out_of_a_turn_wide_is_soon_back_in_its_lane` and
  `wide_cars_get_past_each_other_after_a_turn` (4 courses picked because they
  jammed before): without the follower along the road
- `traffic_at_a_junction_of_one_way_roads_keeps_moving`: without that, and
  without the lane's half-width
- `a_car_leaves_its_lane_by_a_lead_in_and_comes_back_without`: without the
  lead-in
- `a_road_is_laid_out_every_15_m`: with the steps' number rounded up
- `a_road_is_laid_half_a_metre_right_of_the_lanes_middle`: without the 0.5 m
- New code, nothing to fail before:
  `within_its_lane_it_looks_as_far_as_on_the_line` (`path_follower.rs`)

`the_log_names_what_a_standing_car_waits_for` now looks at 18 s, not 40: later a
second car squeezes in beside the one at the wall and nudges it 1.3 m aside, and
it rightly is told of again.

## Play check

Start OilCon002, stand on the pavement by the junction at (2609, 1490) for
some minutes (`--spawn 2620,1503`), then walk 100 m west to the plaza. Cars
should come, turn and go. Watch the four-lane roads too: cars keep closer to
the median now. Keep the log lines `road traffic 0x...: has stood 5 s`, which
name what each car waits for, and run with `--traffic-log`.

Then bring a tank to that junction, drive it round among the cars, and leave it
standing in a lane for a minute. Cars coming out of a turn should fall into
their own lane at once and not drift over the other way's. On a road with two
lanes each way, drive slowly: cars should ease over to pass, not swerve. Watch too for a truck
or army vehicle meeting another wide one at a small junction: they may still
block each other.
