# Goods in a truck's bed and a hard crash (behavioural discrepancy, P3)

Refs issue 1644. Reported from play 2026-12-17: cargo never falls out of a
truck's bed after a crash. Follows [GAPS.md](../GAPS.md) P10, which had no
measurement of the original. There is one now. How a loaded truck drives is
[its own note](loaded-truck-handling.md).

**In short:** the bed goods lie on is now the truck's own solid pieces instead
of a hollow sheet, and no good crosses it. No throw was added. A crash shakes
some goods out over the walls, more the faster it is, and none at 5 m/s.
**It is not the original's share at high speed yet:** crates are near it up to
about 22 m/s, jugs are well under it from 10 m/s up, and jugs lying still on
a flat road nearly all stay at any speed. Why is not established. **Jugs at 15
and 20 m/s are further from the original than before this change** (7% and 13%,
before 11% and 25%, original 19% and 64%).

## Original

Measured in Xenia (360 build), 2026-12-26: two trucks the game itself loads, an
El Grande with crates and launchers (28 and 50 kg) and a T300 with rum jugs
(10 kg), set going at a flat shed wall a few metres off. A good counts as gone
if it is outside the bed 1.5 s after the hit.

| What | Source | Level |
|---|---|---|
| The share of goods gone grows with speed and is never all or nothing (table below) | the recording | Measured |
| Goods stay in touch with the bed, are stopped by it within about 0.2 s, bang about, and mostly leave 0.1 to 0.7 s after the hit, over the sides or out of the top | the recording | Measured |
| The truck loses its speed in one 60 Hz step; at 25 m/s it then rolls back at 2 to 5 m/s | the recording | Measured |
| A vehicle's body collides by its hull set of shapes when it has one, and is built from them | 0x8216BC08, 0x8216A290 ([vehicle-physics.md](../vehicle-physics.md) and `vehicle.rs`) | Recovered code |
| On both trucks that set is solid convex pieces: a floor about 0.4 m thick, side walls 0.2 to 0.3 m, a tailgate, a cab. None of the 121 models with a hull set has a mesh in it | their `PHY2` records | From samples |
| Goods meet those same pieces | the records hold no other collision for a bed; not seen in code | Inferred |
| The bodies' bounce is 0 | 0x8216A290, `PHY2` records | Recovered code |
| A fast body is swept along its path and its next move is limited by the plane it met; how, for a plane that moves, is not decoded | 0x821A0E90, 0x821A0C00 (GAPS P8) | Recovered code in part |
| Anything that throws goods off a bed in a crash | none found or recorded | Unknown |

A few goods fell through the bed's floor in the original. That looks like a
fault of its own and is not copied.

## Ours, before

A good met a bed made of all the model's shapes merged into one hollow triangle
sheet (`CollisionShape::for_model`). It has no inside, so a good pushed past its
face was no longer held. That happens in a hard crash: the truck stops in one
step and its goods come on by up to the speed times 1/60 s (0.42 m at 25 m/s).
What left a settled load went mostly **through** the bed.

## Ours, now

- **Solid bed** (`vehicle::load_bed`, `Physics::add_bed`): the model's hull set,
  each piece solid, as its chassis already had it. A model without a hull set
  keeps the sheet.
- **Nothing crosses it** (`physics/cargo_bed.rs`): after each step a good near a
  bed is swept past it in the bed's own space, stopped at the first face, slid
  along it, and loses the speed it had into it. **Invented** as a method, and so
  are its four small lengths and counts (`SKIN`, `LEAST_MOVE`, `CLEAR`,
  `MOST_FACES`). It never adds speed.
- **Goods take their truck's continuous collision setting** while on it.
  Rapier would otherwise stop the truck each step against its own load: found
  with the solid bed at 20 m/s and over, where the truck crept and lost its
  goods while its velocity still read full speed. The other way round, goods
  swept and the truck not, lets goods out through the walls; an earlier build
  lost the T300's crates through its tailgate with their sweep always on, most
  likely so. Invented; needed by Rapier only.

No value was fitted to the recording.

## Port beside original

The recorded runs replayed in the port's physics, offline, with the two trucks'
own shapes and the goods' own shapes. Each starts from the recorded step before
the hit: every good's place, tilt and velocity, and the truck's velocity and
spin. 48 runs for each recorded one, meeting the wall at different points of a
step. Share of goods gone after 1.5 s.

The shapes were read, offline, from the user's own Xbox 360 game files with this
repository's reader (`m2_assets::x360`). Neither they nor the replay program was
kept, so **the figures in this section can't be checked again from the
repository**; the tests use an invented truck only.

| Speed, m/s | Crates, original | Crates, before | Crates, now | Jugs, original | Jugs, before | Jugs, now |
|---|---|---|---|---|---|---|
| 5 | 0 of 24 | 0% | **0%** | 0 of 74 | 2% | **0%** |
| 8 | 0 of 13 | 0% | **0%** | - | - | - |
| 10 | 0 of 24 | 0% | **0%** | 4 of 71 (6%) | 2% | **1%** |
| 12.5 | 0 of 13 | 0% | **0%** | 3 of 48 (6%) | 2% | **0%** |
| 15 | 0 of 22 | 3% | **1%** | 13 of 70 (19%) | 11% | **7%** |
| 20 | 2 of 35 (6%) | 5% | **5%** | 46 of 72 (64%) | 25% | **13%** |
| 22.5 | 6 of 34 (18%) | 4% | **15%** | - | - | - |
| 25 | 14 of 49 (29%) | 6% | **11%** | 23 of 24 (96%) | 34% | **35%** |
| 30 | 15 of 23 (65%) | 35% | **48%** | - | - | - |

- Through the bed: before, 25 crates and 12 jugs; now none. (One jug of
  the 10 m/s runs, already falling through the floor when the recording's hit
  came, is left out of this count; it is in the 1%.)
- Highest a good went: before, 29 m (crates) and 41 m (jugs, at 5 m/s); now
  14 m and 9.5 m, one good each. Original: 5.4 m.
- **That no good passes the thing hit is not fully met.** One jug of 1,152 ended
  behind the wall (0.2 m thick here) at 25 m/s, before two. Not explained. It
  was not seen on the invented truck: 0 of 28,800 goods in 1,600 crashes at 20 to
  30 m/s, in a throwaway run with the goods in the air as it hit.
- Jugs fell from 11% to 7% at 15 m/s and from 25% to 13% at 20. Goods that used
  to go through the bed explain little of it: none of those at 15 m/s and 4 of
  856 at 20. The rest is not explained.
- The jugs of the recording were often off the bed as it hit, as the ground dips
  there (by 0.3 to 0.4 m on average from 15 m/s up, rising at 25 m/s). Its jug
  shares from 10 m/s up may be too high for a load lying still.

The same trucks with their loads lying still on a flat road, 60 runs each. The
original was not measured so:

| Speed, m/s | Crates, before | Crates, now | Jugs, before | Jugs, now |
|---|---|---|---|---|
| 5 to 15 | 0% | 0% | 0% | 0% |
| 20 | 0% | 1% | 0% | 0% |
| 25 | 1% | 4% | 1% (9 of 11 through the bed) | 0% |
| 30 | 6% | 7% | 2% (35 of 37 through the bed) | 0.3% |

## Where the port still differs

- **Jugs at 15 and 20 m/s**: worse than before, above.
- **Too few leave in the hardest crashes**: crates from 25 m/s, jugs from 10.
  Goods also hop lower: at 25 m/s half the original's crates rose 0.55 m or
  more, ours 0.16 m; its jugs 1.7 m, ours 0.3 m.
- Not established why. Tried and left out, as none came near the original:
  pushing overlapping goods apart (0.3 to 1.0 of the overlap in a step; at most
  5 points more, and higher flights), and a bounce of 0.15 to 0.6 off the bed (no
  change; tried on goods as plain boxes only).
- Our truck does not roll back off the wall at 25 m/s as the original's does.
  Left alone: it is how an empty truck meets a wall.
- Leads: the 360 solver's recovery of squeezed bodies (its settings are known,
  0x82630228, and noted in `physics.rs`; Rapier's differ and it is not ported),
  and its sweep's plane limit (0x821A0C00). A recording of a settled jug load at 20 and 25 m/s
  would show whether those should leave at all.

## Verification

`m2-engine`, `physics/cargo_bed.rs`, on a truck with an invented solid bed:

- `the_harder_the_crash_the_more_goods_leave_the_bed`: 5, 10, 15, 20, 25 and
  30 m/s, twelve crates of 50 kg and twenty jugs of 10 kg, loose from a bump,
  twelve runs each. Crates gone: 0, 0, 0, 13, 19, 26%. Jugs: 0, 0, 0, 1, 5,
  8%. None through the bed or the wall. (That truck's shares, not the game's.)
- `rough_ground_turns_and_hard_braking_keep_the_load`, `a_hard_landing_keeps_the_load`,
  `a_loaded_truck_goes_as_far_as_its_speed_takes_it` (20 and 30 m/s).
- `a_load_stays_behind_its_tailgate_pulling_away_and_cruising`: like the runs in
  which the T300 once lost its crates, 30 s of pulling away and then going on at
  about 11 m/s over bumps while steering, with the truck's continuous collision
  on and off. It fails if goods have theirs on while the truck does not. Not
  repeated with the T300's own bed.
- `an_empty_truck_moves_as_it_does_without_a_bed`.
- On the hollow test bed of P10, `loaded_truck_crash_speed_sweep` (29 runs) has
  no crate go through a wall now, where 28 did; 21 go over one, where 14 did.

**Not run:** the game itself. The bed each truck gets in play, and the time a
good spends loose on real roads, are not checked.

**Play check:** first drive each loaded truck over rough ground, then into a
wall gently (5 to 10 m/s): the load stays. Then flat out on a flat road:

- **T300 with jugs (PirCon002):** expect it to keep nearly all its load, often
  every jug. Only a run-up that bounces the jugs loose as it hits should cost it
  a good share. A full load after a flat run is what this change gives, not a
  failed check, though the original may well lose more.
- **El Grande with crates (OilCon020):** expect none or a few to go, over the
  sides, more often after a bumpy run-up.

With both: nothing through the bed, and the truck never slows or sticks with a
load on. A good behind the wall it hit is the unexplained case above: report it.
