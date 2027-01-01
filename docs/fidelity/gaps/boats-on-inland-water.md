# Boats on rivers and pools above the sea

Behavioral discrepancy · P2 · changed in code, not yet played. Read
2027-01-01. Evidence levels are those of [the fidelity README](../README.md).

1. **Original (recovered code):** each of a boat's four floats takes the
   highest water over its grid of points (`Boat_HighestWaterOnGrid`
   0x82199D40, from 0x82199548). Each point asks `Water_HeightAt`
   (0x821D15A0), which takes the level off the water heights between the
   four grid points round it (0x821D28D8) and adds the first five waves. It
   knows no sea apart from those heights, so a river or a pool carries a boat
   as the sea does. A point with none of its four grid points wet has no water.
   Read again for this change; it agrees with [flight.md](../flight.md).
2. **Ours, before:** `Physics::float_boats` gave every point the sea's level,
   or none in a dry cell. A boat on a river or pool above the sea got no
   push, drag or engine there and lay on the bed.
3. **Correction:** `float_boats` reads the level under each point as
   `Physics::water_at` does (`water_over`, `crates/m2-engine/src/physics.rs`).
   The springs, drag, engine, waves and the wreck's having none of them are
   unchanged.
4. **Where a layer's boat is put** (`place`, `crates/m2-alpha/src/game.rs`):
   on a river or pool it now starts as deep as it floats, as it already did on
   the sea. Before, it was put on the bed, and with its floats working they
   would throw it up from there. That starting depth is **invented** for both:
   the 360 makes the object where its layer has it.

## Where a player meets it (recovered data, the 360's `vz.wad`)

Of 414 boats placed by 923 layers, these stand over water more than 1 m above
the sea:

| Layer | Boats | Place (x, z) | Water | Ground |
|---|---|---|---|---|
| `vz_state_vzacon001` | `Speed Boat`, no `Rider` record: empty | (-1752, 2946), (-1596, 2974) | -15.8 | -19.4 |
| `vz_state_pmccon004` | `Type 14310 (Full)`, with riders | (-2987, -2810) | 101.1 | 90.2 |
| | | (-2873, -2557) | 73.8 | 32.0 |
| | | (-3066, -2273) | 53.6 | 28.7 |

- The moat's two boats share one stretch of water, at least 1 m deep over
  19,000 m². It does not reach the sea.
- PmcCon004's river is at least 1 m deep without a break from its boats down
  to the sea's level. Worked out from terrain and water heights alone: rocks,
  bridges and its steepest places were not looked at, so whether a boat gets
  up it from the sea is not known.

## Still different

- **Between water and dry points.** The 360's level runs down towards -50
  there, also beside the sea. Ours never goes under the sea's level in a cell
  with any wet point ([sea-below-sea-level.md](sea-below-sea-level.md)).
  Unchanged here, to keep the sea as it was.
- **A float that finds no water.** The 360 forgets its eased height and takes
  the next water it finds at once (0x82199EA8, recovered code). Ours eases up
  from -50. Only the sea's edge at a dry cell shows it: a river's level starts
  from -50 at such an edge in both. Not changed.
- **Beside a river's mouth** the water heights rise over the sea's level
  between their points, and a boat there now rises with them. That follows from
  1.
- The ground or water under a helicopter and its rotor wash, rounds hitting
  water and the playtest bot's way out of a boat still go by the sea alone
  (`Physics::sea_at`). Not part of this.

## Verification

- `a_boat_floats_on_a_river_above_the_sea_as_on_the_sea`: 50 m over the sea it
  floats as deep as on it, and a wreck sinks. Fails without the change.
- `each_boat_float_reads_a_rivers_slope_at_its_own_place`. Fails without it.
- `a_boat_on_a_river_above_the_sea_is_placed_afloat`. Fails without it.
- `a_river_past_it_changes_nothing_for_a_boat_on_the_sea` and
  `a_boat_floats_where_the_water_heights_have_the_sea`: the same to the last
  bit as with no water heights. Both pass without the change too.
- `--inland-boat-check` with the player's own data: the boats of the table,
  each on the game's own water heights over a flat bed.
- **Not compared with the running original:** no recording of a boat on a
  river is at hand, so how high it sits and how it rocks there is unmeasured.
- **Play:** the first contract, on foot to the moat before the villa at about
  (-1752, 2946). The speed boat there should float, its deck over the water,
  and drive off when she takes the wheel. Before, it lay on the bed.

[GAPS.md](../GAPS.md) row 29 still says the inland water heights are not
ported. This note replaces that.
