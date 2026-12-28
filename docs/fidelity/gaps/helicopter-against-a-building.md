# A helicopter against a building

Added 2026-12-28 for issue 1753: a VZ attack helicopter floated into a
building and stayed there, neither moving nor firing. Evidence levels are
those of [the fidelity README](../README.md). Addresses are the 360's.

**Behavioral discrepancy, corrected in code, not yet played.**

## What was wrong

A pilot flying to a point sweeps a box ahead of them (`Heli_FlyTo`
0x822D43A8, the sweep 0x822D3CB0). Something in the way tips the way up and
turns it; nothing in the way, and they fly straight on. The port left out of
the sweep whatever the box already touched. So once the box was in a
building's wall, the wall was no longer seen, and the pilot flew into it for
good.

That rule came from an inference of 2026-12-13: the 360 gives its cast no
collector for what it touches at the start, so such things were taken not to
count. The function that does the cast says otherwise (below).

## An earlier fix this undoes

The inference came with a fix for a fault that was seen. On 2026-12-13
(commit 54fb11c4) VzaCon001's vehicle drop stalled among a building's parts:
every sweep started inside one of them and read blocked at 0 m, and the pilot
only went on turning their way up. Leaving out what the box starts in was the
fix. For everything but the ground, the sweep now has the rule from before
that commit again, because it is the original's.

**So that stall could come back, and whether it does is not known.** Deliveries
use the same sweep. What speaks against it:

- The review of this change flew 11 made-up layouts of objects with the old and
  the new sweep, 44 flights each: none stalled with the new, 5 with the old.
- The delivery tests in the engine pass.

Neither has the real place in it. `deliveryspot`, the probe that flies a
delivery at a real place, cannot read the 360's archives, so VzaCon001's was
not flown again. Should it stall there, the cause is to be looked for
elsewhere (the place and shape of the parts, the box, the way it turns):
leaving out what the box touches is not what the original does.

## Measured

Flown at a wall 40 m wide from 10 m up, in the engine alone, 90 s at most (the
port's stand-in helicopter; heights of 40, 70 and 120 m, distances of 6 to
25 m, one point behind the building and one above and behind it):

| | Before | Now |
|---|---|---|
| Wall 10 m ahead, point behind it at 10 m up | Never there, against the wall at 12 m up, for all three heights | There |
| Wall 10 m ahead, point at 57 m up | Never there for 70 and 120 m | There |
| Wall 6 or 7.5 m ahead, point behind it at 10 m up | Never there for 70 and 120 m | There |
| All of them | | 6.4 to 13.4 s |
| The attack order instead of a point | Got clear and fired | The same |

So the attack itself did not hang on a building; flying to a point did. An
attack ordered behind such a flight waits for its end, which never came.

**Inferred:** that this is what was seen in play. No log of that play was kept.
What it does fit: a helicopter placed by a layer had been handed to the
driver of cars for `MoveTo`, or flew to a point and met a wall.

## Compared with the original

| | Original | Level | Ours |
|---|---|---|---|
| The box starts in something and goes further in | Stopped at 0 m: the convex shapes' linear cast 0x8261CEA8 (registered by 0x8260A0B8 and 0x8261BC18) gives the hit to the cast's own collector at fraction 0. It is reached from 0x822D3CB0 through 0x82166880, 0x82166660, 0x82166E90 and 0x82166BE8 | Recovered code; some of its vector instructions could not be read, its comparisons and branches could | The same. Before: not stopped |
| The box starts in something and goes out or along it | Not stopped by it (same function) | Recovered code | The same |
| A building of several parts | The rule goes part by part | **Inferred** (the cast is between convex shapes) | The same |
| Blocked | The way tips up by (1 - the share of the sweep made) x 2 pi a second (0x82DE30F8), and turns by a fan of rays (0x822D3FC8, 0x822D40E0) | Recovered code | The same, unchanged |
| `MoveTo` for a helicopter's pilot | Goal kind 0x20 asks to be at the destination (0x822DC468); `HeliMove` 0x822AEF08 gives that, after `HeliTakeoff` 0x822AF2F8 when it is not in the air. Flat out whatever the goal's `Haste`, `MinAltitude` over the ground at least, done within 2 m across | Recovered code | The same: a path of one point ([helicopter-path-order.md](helicopter-path-order.md)), for one in play or placed by a layer. Before: one with a layer's name went to the driver of cars, one with its template's was refused |

Not compared with the 360 running: no recording or Xenia measurement of a
helicopter at a building was made or found.

## Where the port differs from the mapped notes

- [support-strikes.md](../support-strikes.md) and
  [heli-idle-and-rider-exit.md](../heli-idle-and-rider-exit.md) had
  `Heli_AvoidBlocked` 0x822AE888 as a 10 m sidestep round what blocks it.
  **It is not about obstacles.** It runs when someone is grappled on (bit 0x80
  of the pilot record's +0xD0, set by 0x822BCDC8 from the list
  `GrappleList_Push` 0x821877B8 fills) or when another rider is a hijacker
  (bit 0x80 of the mind's +0x70C, set by 0x822BBAB8). It then heads for a point
  10 m **ahead** at its own height, at 0.8 speed, and holds its fire (recovered
  code). Both notes are corrected. The port has none of it.

## Ours alone

- **Invented (existing, 2026-12-13):** the ground. A terrain cell the box
  starts in is left out and swept again from as little higher as clears it, so
  that a pilot climbs out of ground. Unchanged.
- **Invented:** the place a `MoveTo` names by an object is where that object is
  as the order is given.
- **Port engineering:** `MoveTo` for a helicopter the scripts made that is not
  in play, and for the pilot of a delivery, is as before.

## Unknown

- **Unproven:** that VzaCon001's vehicle drop still gets out from among the
  building's parts it stalled in before 54fb11c4 (above).
- Which building, helicopter and order the report was about.
- How the original's own helicopters fare in the streets of Maracaibo.

## Tests

- `a_pilot_at_a_building_gets_clear_of_it` and `past_the_building_it_attacks`
  (`m2-engine` `physics/heli_path_tests.rs`);
  `a_pilots_sweep_is_stopped_only_going_further_in`
  (`physics/delivery_tests.rs`). They fail with the old sweep.
- `a_helicopters_pilot_flies_to_the_place_the_scripts_give` (`m2-alpha`
  `mission.rs`) fails without the `MoveTo` change.

## Play check

Draw attack helicopters near tall buildings in Maracaibo and watch whether they
keep moving and shooting. One that meets a wall should climb or turn along it.
A helicopter the scripts send to a place logs `flies ... to ... (MoveTo)`, then
`'s path: Done`.

Then VzaCon001's vehicle drop: call it and watch the helicopter come in, let go
of the vehicle and leave. It should not hang among the parts of the building
there. Do the same for a delivery called close beside a building.
