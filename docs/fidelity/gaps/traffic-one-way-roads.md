# Traffic jams at a city junction: one-way roads and who is ahead

Refs #1755 (traffic in wrong lanes and stopping at junctions). This removes
one cause of cars standing for good. It does **not** claim to fix the issue.
Evidence levels are those of [README.md](../README.md). "Read" means read in
the 360 program on 2026-12-27 for this step.

Class: Functional bug. Priority: P1. Seen in play and measured.

## What was measured in the game

Road cars within 200 m of the junction at (2609, 1490) in OilCon002, 150 s a
ride, 10 rides of the original (Xenia) and 6 of the port, on a commit of main
before this step:

| | Original | Port |
|---|---|---|
| Cars crossing the junction, a minute | 4.6 | 0.4 |
| Time standing still | 32 % | 92 % |
| Speed while moving | 26 km/h | 8 km/h |

About 1 in 20 single values of that comparison can wrongly say "differs". This
step has **not** been measured that way yet.

## The cause

Two rules of the port kept cars waiting for each other for good, and nothing
in the port ends such a wait:

1. It drove one-way roads both ways. Two cars met nose to nose, on the road or
   where it joins a junction.
2. "The car ahead" was whichever lay before a car's nose. Of two side by side
   in one lane, each lay before the other's, so each waited for the other.

A third made the first worse: off a junction a car made for the second point
of its next road, and cut the corner across the cars coming the other way.

Shown on the disc's own roads within 200 m of that junction, with the port's
driving code and physics on flat, empty ground (6 cars kept out, 300 s to
settle, then 150 s measured, 20 runs):

| | Time standing | Runs with over 10 % standing |
|---|---|---|
| Main | 39.7 % | 14 of 20 |
| This step | 0.05 % | 0 of 20 |

In parts (8 runs each): main 43 %, with one-way roads 22 %, with the near end
as well 7 %; what was left was the second rule. In main every jam was a pair
or ring of cars waiting for each other, and it grew with time.

**That model stands 40 % where the game stands 92 %.** So props, people, slopes
or something else may hold cars in the game too. That is **Unknown**, and the
new log line below is there to name it. The model puts cars out in its own way,
so its count of cars crossing is not to be set beside the game's.

## What the original does, and ours

| | The original | Level and source | Ours now |
|---|---|---|---|
| Which roads are one-way | A road with a `LaneDirection`, whose first `LaneData` strip, and no other, is a lane of traffic | Recovered code, read: 0x8223E9D8. Recovered data: 414 roads of the 360 disc have a direction, 124 by a record of their own; 411 count as one-way | The same |
| Which way | 0: from the path's first point to its last. Any other: back | Recovered code, read: 0x8223DC58. The data agrees: of 887 junctions of two or more driven roads, only 9 have a one-way road in and no way on | The same |
| Turning into one | Not from its wrong end | Recovered code, read: 0x8223DC58, asked for each arm by 0x822B9828 | The same |
| No road it may enter | It is given its own road again; where it then drives is **Unknown** | Recovered code, read: 0x822C0FD8 | **Invented:** it goes on along a closed road, keeping a quarter of the width to the right. The 9 junctions above only |
| Coming out on one | It faces the one way | Recovered code, read: 0x8226C618 | The same |
| Its lane's place | The first strip lies half to each side of the road's line | Recovered code, read: 0x8223E508, 0x822BA8C8 | The same for one-way roads. Others as before |
| The car ahead | Of those on its road, lane and way, the nearest further **along the road** | Recovered code, read: 0x822B8710 | The same |
| Whether that car is in line | The direction **to it** is within 0.7 (cosine) of its own heading; if not, half speed | Recovered code, read: 0x822B90A0 | The same. It compared the two headings |
| Where it starts on the next road | At the end by the junction, place 0 or 1 | Recovered code, read: 0x822BAB20 | It makes for that end first |
| Its lane there | Its own lane's number, or else the highest the road has | Recovered code, read: 0x822C0FD8 | The same |

Counts of disc data were made with a reader of our own and are of the 360 disc.
The PC data was not compared.

## Why a car stands: the log

A road car that has kept within a metre for 5 s is told of once, always, with
no switch:

```
road traffic 0xf2000003: has stood 5 s on road 0x121e46 at (2475.1, 0.1, 1535.0): vehicle 12 in the way
```

What follows the place: the thing `in the way`; `a car ahead` or `the player
on foot`, with how far off and where; `its road leads nowhere`; or `nothing`,
with the speed it wants: it is stuck for a reason its driver does not know. It
only tells and changes nothing. `--traffic-log` ([traffic-log.md](traffic-log.md))
still gives the whole course of each car.

## Still not as the original

- **What stops the look ahead.** The original's leaves out loose things of up
  to about 100 kg (0x822B8C68, 0x822E3558: recovered code, read). Ours stops
  for anything but the ground. In the game this may be a further cause.
- **Stop lines, lights, yields** (0x822B9210, 0x82234B38) and **closed
  destroyed roads** (0x82263058): none ported. Lights were written for this
  step and taken out again: in the model above they left cars standing 4.2 % of
  the time against 0.05 %, with no run jammed.
- **The turn itself.** The original picks its way by 0x822C0FD8 from the arms
  that fit; the port picks evenly among the roads. The points through the
  junction (0x822E4D48) are not laid.
- **`LaneData` of a road's own**, on 200 roads of the disc, is not read; the
  template's is used.
- **The player on foot in the way** (0x822B8AA8) is a rule of its own there.

## Taken from earlier work

- The blocked branch for #1755 (`cez/71b60aab`): the aim at the near end, and
  the idea that "ahead" goes by the place along the road. Not taken: its path
  follower and its invented way out of a stand-off.
- Drafts 992 and 1655 (flow control, road closures) and 999 (dynamic roads):
  nothing.

## Checks

On made-up roads with the real physics (`crates/m2-alpha/src/roads.rs`); each
fails with the old rule put back:

| Test | Old rule |
|---|---|
| `traffic_at_a_junction_of_one_way_roads_keeps_moving` | All three together: all four cars stand for good |
| `two_side_by_side_in_a_lane_both_get_away` | Ahead by nose: both stand for good |
| `turns_off_up_no_one_way_road`, `they_come_out_on_the_rings_ahead_in_view` | One-way roads both ways |
| `turns_off_onto_a_road_that_meets_the_junction` | Aim at the second point |
| `turns_off_into_a_lane_its_new_road_has` | Lane number kept |
| `the_log_names_what_a_standing_car_waits_for` | No such line |

To look at in play: `--spawn 2620,1503` in OilCon002, on the pavement by the
junction at (2609, 1490), 3 to 5 minutes; then the loop west of it at (2475,
1535). Cars should keep to one direction on the 18 m roads there. Keep every
`has stood` line.
