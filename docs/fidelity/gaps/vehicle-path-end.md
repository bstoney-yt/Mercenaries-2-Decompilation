# When a vehicle's path is finished

Added 2026-12-28. Vehicles the scripts send along a path (`Ai.Goal`
`PathMove`) or to a place (`MoveTo`): `crates/m2-alpha/src/paths.rs`.
Evidence levels are those of [the fidelity README](../README.md). Addresses
are the 360's.

**Behavioral discrepancy, corrected in code, not yet played.** The port
counted a path's points one by one, each only within 3 m (invented). A
vehicle that passed one wide steered on along the path but never had it
reported finished, and the goal's callback never ran. In ChiCon009 the
ambulance is sent off beside its path's first point, not facing it, and drove
past it (seen in a test run, whose log is not in the repository). The contract also ends by a distance check
of its own, the ambulance within 10 m of the drop-off, which needs no path
to finish; whether the ambulance comes that near on its path was not seen.

## What it does

| | Original | Level | Ours |
|---|---|---|---|
| A path's points | None is waited for. The follower's nearest place only moves on along the path (0x822E2770, 0x822E5B40), and what lies behind it is dropped (0x822E5D28) | Recovered code | The same |
| The end | 0x822BECB0, asked by `MindPathMove` 0x822B4538 and by the car's (0x822AC458), tank's (0x822B6150) and boat's (0x822A8028) moves: less left along the path (0x822E2F30) than half the larger of the box's width and length (mind +0x2C0) and 0.4 m (+0x2BC, set in 0x822BE240) | Recovered code. The 0.4 is for a goal that is a place; **Inferred** that a path's is one (a target object's model can give another value) | The same, 0.4 m always |
| One place alone | The same test, or that near the place, flat | Recovered code | The same |
| Before the path | `MindPathMove` needs state bit 25 (arrived), so the planner puts `CarMove`, `TankMove` or `BoatMove` before it, to where on the path the goal starts, asking 15, 16 or 20 m/s (0x822AC580, 0x822B6308, 0x822A8188) | Recovered code; that the plan is this one is **Inferred**, as for [helicopters](helicopter-path-order.md) | The same. It was missing: a vehicle beside a path's far end stayed there |
| `Loop`, `Bounce` | The path, or the path turned round, is put on the end of what it follows (0x822B4538, 0x822C1390) | Recovered code | The same. It started again on the path's first stretch, so a `Loop` whose ends are apart was not driven back to its start |
| A boat's steering | At the path follower's point, its reach 1.5 to 2 lengths by its speed over the larger of the speed asked and 25 m/s (0x822A7C30) | Recovered code | The same. It went straight at each point |

Not compared with the 360 running: no recording or Xenia measurement of a
vehicle on a script's path was made or found.

A helicopter's path uses the same measure of what is left. Past the end of a
stretch it now counts nothing of that stretch, not less than nothing (the
360's place on one is kept to 0..1, 0x822E5878, recovered code): before, one
that ran on far past a corner could have been taken to be done.

## Ours alone

- **Inferred (existing):** straight lines between the path's points, where
  the 360 has Hermite curves (0x822E6020), so what is left is a little
  shorter than the 360's; stretches with no half-width (0.7 of the
  vehicle's width and 0.1 m in the 360, 0x822C1390).
- **Ours (existing):** with no way found to the place, and for a boat
  always, a straight line from where it stood.
- **Inferred (existing):** at the end it parks.

## Not ported

- `MoveTo` still drives at a path's speeds (50, 25 or 40 m/s times the
  `Haste`), not at the 15, 16 or 20 m/s of the 360's own moves.
- The first think's reach of 1.5 lengths (0x822C1520), for these vehicles.
- The search for a way between a path's points, and a boat's.
- Placed vehicles' patrols and road traffic have code of their own
  (`traffic.rs`, `roads.rs`) and are unchanged.

## Tests

- `a_path_with_a_point_passed_wide_is_driven_to_its_end` and
  `a_path_whose_end_is_beside_the_truck_is_still_driven_from_its_start`
  (`m2-alpha` `traffic.rs`): a truck driven by the physics. Both fail with
  the old code.
- `sent_off_beside_its_first_point_it_drives_round_corners_to_the_end`: sent
  off as the ambulance is (not its real path), it gets round square corners
  up to 6.4 m wide of their points and to the end.
- `a_driver_cleared_partway_along_its_searched_way_parks` (`paths.rs`): goals
  cleared (`Ai.RemoveGoal`) on the way to a path's start or to one place.
- `overshooting_a_corner_takes_nothing_off_what_is_left`,
  `it_has_arrived_half_its_wider_side_and_0_4_m_short`,
  `a_boat_reaches_one_and_a_half_to_two_lengths` (`m2-engine`
  `path_follower.rs`).

## Play check

ChiCon009: meet the ambulance, stay out of it and guard it while it drives
itself to the drop-off. The log should have `paths: ... at point N of ...`
with N going up, and the escort should complete there.
