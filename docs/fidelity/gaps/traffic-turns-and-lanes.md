# Why cars stood at the city junction in OilCon002: steering, turns, lanes

Refs #1755 and #1741. Follows
[traffic-one-way-roads.md](traffic-one-way-roads.md) and
[oilcon002-armoured-trucks.md](oilcon002-armoured-trucks.md). Evidence levels
are those of [README.md](../README.md). "Read" means read in the 360 program
on 2026-12-27 and 28 for this step.

Class: Functional bug. Priority: P1. **The jam is not cleared**: measured in the
game since, provisionally, cars still stood 65 to 68 % of the time against the
original's 32 % ([the reports](traffic-along-the-road.md#what-was-measured-before-it)).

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
| How it drives them | Its path follower, over the turn and on along the next road | Recovered code, read: 0x822C0958, 0x822C1240; the follower is 0x822E2770 | The same follower through the junction. **The port's own:** within a turn it lets go of each point within 6 m or once past it. On the road itself it [follows its lane](traffic-along-the-road.md) since. **Invented:** see [coming out wide](#coming-out-of-a-turn-wide) |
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

## Still open

- **Nothing ends a stand-off** once two cars, or a car and a plant, are nose to
  nose. No way out was found in the original either. In the model the cars left
  standing are nearly all at that plaza.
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
- **Inferred, from the report's averages:** 11.0 % and 10.7 % of 120 s and
  29.1 % of 44 s are 13.2, 12.8 and 12.8 s, and their spread between runs is 6.1,
  6.3 and 6.3 s. The same time for all three, whatever the length watched, looks
  like **one late start** of some 13 s in each run, not stops on the way. What
  they would be late for is **Unknown**: each truck's model is read from the
  install once its layer is in, and how long that takes was logged nowhere.
  Since then a cause is proposed, not shown to be all of it. Draft PR 1852,
  made for it, was measured in the scene and still **differs** from the
  original in the trucks' way:
  [streaming-wait-vehicles.md](streaming-wait-vehicles.md#what-supports-it-and-what-is-not-shown).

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

With tank-sized boxes in that junction test, 7 of 40 courses jam with the turns
and none without. With a car's size none jam with them and 11 of 40 without.
The disc's junctions are mostly wider than the test's. So **two large vehicles
turning at a small junction may still block each other**. Fewer do
[since](traffic-along-the-road.md#courses-that-jam).

## Play check

Start OilCon002, stand on the pavement by the junction at (2609, 1490) for
some minutes (`--spawn 2620,1503`), then walk 100 m west to the plaza. Cars
should come, turn and go. Watch the four-lane roads too: cars keep closer to
the median now. Keep the log lines `road traffic 0x...: has stood 5 s`, which
name what each car waits for, and run with `--traffic-log`.
