# Nobody walked the city streets

Added 2026-12-29, from the play test of that day on main 81ad223c: cars drove
a city street, nobody walked it. Class: Functional bug (the port's own).
Priority: P1. Fixed, **not yet played**. The original's rules are in
[population-density.md](../population-density.md).

## Two causes, each enough alone to lose people

1. **The zone of a contract that is not on.** The placer took a passer-by's
   zone from every layer of the archive (`WorldIndex::walker_at`), loaded or
   not. The vehicles take theirs from the loaded layers only. Over a city lie
   the zones of each act and of each contract there, many of priority 32
   alike. Where one not loaded ruled, whoever was put out belonged to a layer
   that was not in: they never came in, and held the zone's places for 10 s
   (`PLACED_WAIT`), then the next did the same. If that zone wanted nobody,
   none was put out.
2. **Put out past 70 m.** People came into play within 70 m of her, a rule
   made for the walkers at fixed points that the placer has replaced. The
   placer's spot may lie farther: on a long road the ring is stretched
   (0x8223F3F8). Those too held a place for 10 s and never came.

Not a recent change: the first is as old as the zones (ebf97720, 2026-10-14)
and went over into the placer (83b34138, 2026-12-05); the second is of
2026-12-05 (800cfad9). Civilians were seen in earlier play tests. Fits, but
not checked against their logs: a contract there brings its own zone in, and
layers place people of their own.

## How much of the cities (360 disc, 281 zones in 130 layers)

A grid over each city's zones that want more than one person: how many points
are ruled, over all layers, by a zone not loaded. Which layers are in is
taken from their names (each act's city layers, no contract): inferred. The
new game's start script does load the first act's.

| Zone | People wanted | Points lost to a zone not loaded |
|---|---|---|
| Maracaibo's centre, act 1 | 20 | 673 of 673 (OilCon002's over 622) |
| Maracaibo's centre, act 2 | 6 | 679 of 679 |
| Maracaibo's centre, act 3 | 6 | 671 of 671 |
| Maracaibo's outskirts, act 1 | 2 | 20 of 407 |
| Caracas, act 2 (Allied; Chinese) | 6 | 4338 of 4340; 4064 of 4064 |
| Caracas, act 3 | 6 | 1482 of 1482 |

The zones hold where they are used on the PC too only if its data is the
same: it too has 281 (`population.rs`). Not compared one by one.

## The original and the port

| Rule | The 360 | Level | The port now |
|---|---|---|---|
| Which zones count | One list for people and vehicles (0x82233B88, 0x82233A30). A zone joins it as its object is made (0x823FF9B0, 0x82234440), leaves as it goes (0x823FFA18, 0x822342F0) | Recovered code | The zones whose layer is in, for both |
| That a layer's objects are there only while it is in | | Inferred | The same |
| Where one put out comes in | Made at once on the placer's spot (0x8226C618), kept to 100 m while seen (0x82263318) | Recovered code | Within 100 m, seen past 50 m, once their model is in |
| Two zones of equal priority | The one whose edge is nearer (0x82233A30) | Recovered code | **Differs, not changed:** the lower entity, for vehicles too |
| Near and far zones | Zones move between a near and a far list by her place (0x822336C8), and only the near one is searched | Recovered code | All loaded ones; not expected to matter round her |

## When nobody walks by, rightly

- A pursuit is on: none wanted (0x82266090).
- She is afloat or flying, 15 m up or more (0x82266090).
- The zone there wants none or one: a contract's own often wants one.
- No road with a walkway on the rings. In Maracaibo's centre 190 of the 202
  roads driven have one, and none is over 90 m from one that does.
- Not looking down the street: a spot must be in view (0x8226BF00).

## What a play log shows

- `passers-by: N put out on the rings (..., M wanted)`: the placer works.
  None at all: a pursuit, no zone, or no walkway.
- New: `passers-by: "..." never came in at (x, z), layer ... not loaded`, or
  `loaded: out of view, their model still loading, or no room`.

## Tests

- `a_contracts_zone_that_is_not_loaded_keeps_no_passers_by_away` (`roads.rs`):
  placer and people for ten seconds on a street under both zones; 6 of 6 walk
  it. With either cause put back: 0.
- `--passers-by-check` with `--mission`: a street of Maracaibo's centre. Needs
  the game's files.
