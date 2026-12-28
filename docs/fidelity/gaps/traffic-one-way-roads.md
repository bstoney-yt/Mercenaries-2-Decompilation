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
step was measured since: 0.2 cars a minute, 90 % and 9 km/h, no better. Why, and
what was changed then: [traffic-turns-and-lanes.md](traffic-turns-and-lanes.md).

## One cause, shown in a model

Not seen in the game itself: read in the code and shown on the disc's roads, as
below. Two rules of the port kept cars waiting for each other for good, and nothing
in the port ends such a wait:

1. It drove one-way roads both ways. Two cars met nose to nose, on the road or
   where it joins a junction.
2. "The car ahead" was whichever lay before a car's nose. Of two side by side
   in one lane, each lay before the other's, so each waited for the other.

A third made the first worse: off a junction a car made for the second point
of its next road, and cut the corner across the cars coming the other way.

Shown in a model: the port's driving code and physics on the disc's own roads
round that junction, on flat, empty ground, 6 cars kept out 60 to 200 m from it
and taken away past 200 m, 300 s to settle, then 150 s measured, 60 runs:

| | Time standing | Runs with over 10 % standing |
|---|---|---|
| The rules of main put back | 21.9 % | 21 of 60 |
| This step | 3.0 % | 4 of 60 |

**Cars can still jam.** All but one of the 21 cars that stood 5 s in these runs had
another in its look ahead, most of them where roads cross at the plaza west of
the junction. Nothing in the port ends that, and no way out of it was found in
the original either. An earlier model
that took cars away only past 250 m gave 39.7 % on main and 0.05 % with a first
form of this step (20 runs each), so the figures depend much on the model; the
direction does not. In parts, by that earlier model (8 runs each): main 43 %,
with one-way roads 22 %, with the near end as well 7 %; what was left was the
second rule.

**That model stands 22 % where the game stands 92 %.** So this may be a
small part of the jam in the game: props, people, slopes or something else may
hold cars there too. That is **Unknown**, and the
new log line below is there to name it. The model puts cars out in its own way,
so its count of cars crossing is not to be set beside the game's.

## What the original does, and ours

| | The original | Level and source | Ours now |
|---|---|---|---|
| Which roads are one-way | A road with a `LaneDirection`, whose first `LaneData` strip, and no other, is a lane of traffic | Recovered code, read: 0x8223E9D8. Recovered data: 414 roads of the 360 disc have a direction, 124 by a record of their own. By their templates' lanes all 414 are one-way; by the lanes some roads have of their own, 407 | The same, by the template's lanes |
| Which way | 0: from the path's first point to its last. Any other: back | Recovered code, read: 0x8223DC58. The data agrees: of 887 junctions of two or more driven roads, only 9 have a one-way road in and no way on | The same |
| Turning into one | Not from its wrong end. This looks at the first strip alone, where the row above looks at all four | Recovered code, read: 0x8223DC58, asked for each arm by 0x822B9828. Recovered data: no road of the disc has a second lane of traffic beside such a first strip, so the two never differ there | The same, as two rules |
| No road it may enter | It is given its own road again; where it then drives is **Unknown** | Recovered code, read: 0x822C0FD8 | **Invented:** it goes on along a closed road, keeping a quarter of the width to the right. The 9 junctions above only |
| Coming out on one | It faces the one way | Recovered code, read: 0x8226C618 | The same |
| Its lane's place | The first strip lies half to each side of the road's line | Recovered code, read: 0x8223E508, 0x822BA8C8 | The same; the others too [since](traffic-turns-and-lanes.md) |
| The car ahead | Of those on its road, lane and way, the nearest further **along the road** | Recovered code, read: 0x822B8710 | The same |
| Whether that car is in line | The direction **to it** is within 0.7 (cosine) of its own heading; if not, half speed | Recovered code, read: 0x822B90A0 | The same. It compared the two headings |
| Where it starts on the next road | At the end by the junction, place 0 or 1 | Recovered code, read: 0x822BAB20 | It makes for that end first |
| Its lane there | Turning left the lowest number the road has; turning right the highest; straight on, or with only one road to take, its own lane's number or else the highest | Recovered code, read: 0x822C0FD8, the turn from 0x822B7DB8. That type 1 is left and 2 right: Inferred, from the heading's sign and from which lanes may ask for them | The same |
| What counts as straight on | The two roads lie 135 degrees or more apart, seen from the junction's middle; under 45 is back the way it came, else a side | Recovered code, read: 0x8223D340, 0x8223D180, 0x8223D608 | The same for the lane. Which road it takes is not chosen by it |
| The lane it wants from there | The one it turned into | Recovered code, read: 0x822BAB20 | The same |
| Two cars both still in the junction | Neither is ahead of the other: a car's place is kept within its road's ends. The look ahead still stops the one behind, but late | Recovered code, read: 0x822BAA28 (the clamp), 0x822B8710 (strictly further) | The same, but from 6 m before the old road's end, where the port hands a car on; the original does so at the end. In a test at 6 m/s the one behind nudged a car with no driver by 1.3 m; by main's rule it stopped 12 m short |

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
  step and taken out again: in the earlier model above they left cars standing
  4.2 % of the time against 0.05 %, with no run jammed.
- **The turn itself.** The original picks its way by 0x822C0FD8 from the arms
  that fit: left only from the inmost lane, right only from the outmost, and
  never back. The port picks evenly among the roads. The points through the
  junction (0x822E4D48) are laid [since](traffic-turns-and-lanes.md).
- **`LaneData` of its own** is not read; the template's is used. 200 entities of
  the 360 disc have it, 180 of them road records in the layers (recovered data).
  On 7 roads with a direction that makes a difference.
- **The player on foot in the way** (0x822B8AA8) is a rule of its own there.

## Taken from earlier work

- The blocked branch for #1755 (`cez/71b60aab`): the aim at the near end, and
  the idea that "ahead" goes by the place along the road. Not taken: its path
  follower and its invented way out of a stand-off.
- Drafts 992 and 1655 (flow control, road closures) and 999 (dynamic roads):
  nothing, because none of them touches what is changed here. What they have
  right and a later step should reuse: what `PopulationFlow` means, the 30 s
  round of the lights and the speeds at a line; that a car held at a line must
  not be handed on to the next road (1655); and which roads close when a bridge
  piece goes (999, 1655). Left for now: the lights add standing in the model
  above, a yield holds a car until another has gone, and closing roads leaves
  fewer ways on; all wait until cars are seen to move in the game. Not to be
  reused for cars: 992's order of turns with its 0.2 chance, which is that of
  the people on the sidewalks (0x822FF590).

## Checks

On made-up roads. Each was run with only the rule named put back to the old one,
and failed:

| Test | Old rule put back |
|---|---|
| `the_car_ahead_is_the_one_further_along` | The nearest car before its nose |
| `a_car_ahead_is_in_line_by_the_way_to_it` | In line when both face alike |
| `turns_off_up_no_one_way_road`, `they_come_out_on_the_rings_ahead_in_view` | One-way roads both ways |
| `turns_off_onto_a_road_that_meets_the_junction` | Aim at the second point |
| `turns_off_into_the_lane_of_its_turn` | Its own number or the highest, at every turn |
| `keeps_the_lane_it_turned_into` | The lane wanted on the road before, still wanted after the turn |
| `a_roads_own_direction_goes_before_its_templates` | The template's direction alone |
| `against_the_way_she_is_in_its_way_where_it_drives` | The strip on the road's line |
| `the_log_names_what_a_standing_car_waits_for`, `the_log_names_the_car_or_player_ahead` | No such line |

Two show the jams themselves, and need several old rules at once to fail:
`two_side_by_side_in_a_lane_both_get_away` (both the first two: both cars stand
for good) and `traffic_at_a_junction_of_one_way_roads_keeps_moving` (one-way
roads, the nearest before its nose and the aim: with the first of its three
seeds two of the four cars stand for good; the other two were not looked at).
`a_car_stood_in_a_junction_holds_the_one_behind` pins what already held.

To look at in play: `--spawn 2620,1503` in OilCon002, on the pavement by the
junction at (2609, 1490), 3 to 5 minutes; then the loop west of it at (2475,
1535). Cars should keep to one direction on the 18 m roads there. Keep every
`has stood` line.
