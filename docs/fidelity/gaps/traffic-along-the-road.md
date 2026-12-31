# Road cars keep to their lane from a turn to the next junction

Refs #1755. Follows [traffic-turns-and-lanes.md](traffic-turns-and-lanes.md).
Evidence levels are those of [README.md](../README.md). First made as draft
PR 1861, which this replaces; the functions named were read again on 2026-12-31.

Class: Functional bug. Priority: P1. **Not measured in the game**: the scene
traffic-city is closed for now, and a request made for PR 1861 on 28 December
gave no result (one ride of the six needed; the others ran too slowly to
count). So nothing here says the jam at the city's junction is cleared.

## What was wrong

A car followed laid points only through a junction. It let go of its turn within
6 m of the new road's first point and then headed straight for that road's next
point, which can be 80 m on. One that came out wide so drove slantwise across the
other way's lane all the way there, and two wide ones met nose to nose.

## The original, and ours

| | The original | Source, all recovered code | Ours now |
|---|---|---|---|
| Its way | One list of points: the turn's, then its lane's to the next road's end. The road's begin 5 m in after a turn (a tenth of the road if that is less), one every 15 m; the number of steps is rounded down, and is 5 at least | 0x822C0958, 0x822C1240, 0x822E55A0, 0x8285D5F0 | The same (`roads.rs` `laid`) |
| Its place across the road | 0.5 m further to the right than its lane's middle, whichever way it goes. A turn's points have no such offset | 0x822E55A0 with the 0.5 at 0x820D9EDC; 0x822E4D48 | The same |
| How closely it keeps to it | Half its lane's width is taken off its distance from the line before its reach shortens | 0x822E5308, 0x822E4BF8, 0x822E49D0 (+0x20), 0x822E2770 | The same (`Follower::update_in_lane`). Other vehicles' paths have none: what the original gives those is not traced |
| Out of the lane it wants | From where it is, a metre on as it heads, then in the other lane from its speed's metres and 10 more further along; 15 m of half-width till there | 0x822AA748 sets the mind's +0x70F bit 0x20, 0x822C0958 lays the way | The same (`Along::leaving`) |
| Back into it | Straight from its place along the road | The same two, the bit cleared | The same |

**The port's own, inferred, not the original's:**

- Straight lines between the points for the original's curves (0x822E6020).
- One more point at the road's end, in the lane's middle, where our turn begins.
- A point of the road also counts as reached once the follower has the car level
  with it, however far to the side. The original ticks off no points: it goes by
  how far along its road a car is, and looks 1.5 m ahead for the road's end
  (0x822B9A30, 0x822BA6D8, 0x822BAB20).

**Not ported:** laying the way anew while held up in the lane it wants
(0x822AA9B0).

## Courses that jam

Headless, on made-up flat roads 8 m wide round two junctions
(`round_the_one_way_pair`), four cars, 40 courses. A course jams when a car goes
under 30 m in its last 30 s. Counted on 2026-12-31 on main 7553ee782:

| | Main | This change | Main with PR 1952 | This change with PR 1952 |
|---|---|---|---|---|
| Tank-sized, 2 minutes | 7 | 3 | 6 | 0 |
| Tank-sized, 4 minutes | 11 | 4 | 14 | 0 |
| Car-sized, 2 minutes | 0 | 0 | 0 | 0 |

PR 1952 (draft) changes the engine's push and the hold's brake. The first two
columns are what this change does by itself. It does not show how the city's
junction behaves: there are no buildings, people, slopes or lane changes in it.

To count again: `cargo test -p m2-alpha --bin m2-alpha -- --ignored --exact
--nocapture roads::tests::how_many_courses_jam` (several minutes).

## Still open

- **Two wide cars can still block each other** in the mouth of a small junction.
  Nothing here ends that. The original's search for a way round what its
  follower's ray meets (0x822BED80) is not the missing piece: the ray is cast
  only while the top byte of the mind's +0x14 is 0. **Inferred:** that is someone
  on foot. Not read through: its way back to a road (0x822ABC90) and the tanks'
  own road task (0x822B78D8).
- Stop lines, lights, the choice of turn and loose things under 100 kg are as
  the notes before this one say.

## Checks

On made-up roads (`m2-alpha` `roads.rs` unless named). Each was run with its
part switched off, and failed:

| Test | Fails without |
|---|---|
| `a_car_out_of_a_turn_wide_is_soon_back_in_its_lane` | the follower along the road |
| `wide_cars_get_past_each_other_after_a_turn` (4 courses that jammed) | that, and passing a point it is level with |
| `traffic_at_a_junction_of_one_way_roads_keeps_moving` | that, and the lane's half-width |
| `a_car_leaves_its_lane_by_a_lead_in_and_comes_back_without` | the lead-in |
| `a_road_is_laid_out_every_15_m` | rounding the steps down |
| `a_road_is_laid_half_a_metre_right_of_the_lanes_middle` | the 0.5 m |
| `within_its_lane_it_looks_as_far_as_on_the_line` (`path_follower.rs`) | the half-width in the follower |
| `a_turn_is_laid_through_the_junction` (`road_driver.rs`) | the turn's own half-widths |

`the_log_names_what_a_standing_car_waits_for` now looks at 18 s, not 40: later a
second car squeezes in beside the one at the wall and nudges it aside, and it is
rightly told of again.

## Play check

Stand by the junction at (2609, 1490) near the Oil headquarters in OilCon002 for
two minutes, with `--traffic-log`. Cars should fall into their own lane at once
as they come out of a turn, keep it, and not stand still for long. Then leave a
tank in a lane for a minute: cars should ease over to pass, not swerve.
