# PmcCon004: the bot's way north led through a river

A fault of the playtest bot's own way finding (`crates/m2-alpha/src/route.rs`),
not of the game. The bot is the port's own tool: the original has no such
thing, so its numbers are **invented**.

## The place

The drive north to Solano's bunker, at about (-2860, -1500), on the nights of
2026-12-28 and 2026-12-29.

- **Original (recovered data, the 360's `vz.wad`):** a river runs there in a
  ravine, its surface at about -19 m over a bed at -30 m at (-2852, -1498).
  Nothing solid crosses it there: no bridge, no road, only rocks and trees.
  The road climbs the valley to the west, by (-3047, -1445), (-3012, -1476)
  and (-2995, -1616), and crosses the river on a bridge from (-2935, -1701) to
  (-2849, -1784).
- **Ours:** the ground heights the bot logged at seven points of its fall are
  within 0.5 m of the 360's terrain mesh. No missing ground or bridge was found
  at this place.
- The contract's scripts shell two places (`lnrg_destroybridge1` and `2`), both
  800 m or more further north. They have no part in this.

## The cause

The way finder took ground under the sea's level for water, and nothing else.
A river's bed over the sea's level was ground to drive or walk on.

- **2026-12-29:** planned again on the 360's terrain, water heights and roads,
  the way from (-2837, -1360) goes through 11.5 m of water at (-2849, -1498).
  Her truck was in the water at (-2852, -1498).
- **2026-12-28:** on foot from (-2878, -1527) the way was 339 m through the
  river (the log: 340 m). The log has her back at that spot
  about every 31 s until the run was stopped. **Inferred:** she swam, climbed
  out at the same bank and was led in again.

A vehicle in a river sinks as in the sea. That is the original's rule and was
already ported: its water queries 0x821D1498 and 0x821D15A0 read the water
heights at the point (0x821D28D8). It is not changed here.

**Now:** a river's or pool's bed more than 0.5 m (`FORD`, invented) under its
surface counts as the sea's does: never driven into, and walked into only where
there is no other way. From the same places the ways reach (-2995, -1616) dry,
and the bridge's far end on foot.

## Not settled

- **The LAVIII's fall on 2026-12-28.** It left the ground at about
  (-2921, -1505) doing 18 m/s, while its way led west. **Inferred:** too fast
  for the bend, as the bot only comes off the throttle and does not brake. Not
  proven, not changed. To log: speed, steering, throttle and the point headed
  for, ten times a second, from 3 s before a fall.
- **The LAVIII's wreck on 2026-12-29** at (-2742, -333), after it turned over,
  is another place and was not looked into.
- **Why build b88da57460 passed.** `autoplay.rs`, `route.rs`, `road_graph.rs`
  and `physics.rs` are the same there as in 2eceef15, which failed on
  2026-12-23, and rivers already sank vehicles in both. **Inferred:** chance.
  The log of the night that passed was not at hand.
