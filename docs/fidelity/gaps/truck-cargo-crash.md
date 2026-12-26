# Cargo stays in a truck's bed after a hard crash (behaviour, P3)

Issue 1644, reported from play on 2026-12-17. This note follows
[GAPS.md P10](../GAPS.md#p10) and replaces its "Ours", figures and tests,
which are from before the throw below.

A hard crash now throws the goods out. **The rule is invented**: what the
360 does to a load in a crash is still **Unknown**.

1. **Original**
   - **Unknown:** whether a 360 truck loses its goods in a crash, from what
     speed, over which side, and at what speed they leave. No page here
     records code that reads or sets a good's velocity for a crash, and no
     recording of one exists.
   - *When they wake.* Goods are added to the world asleep (activation
     argument 0, 0x82165A18, recovered code; its meaning inferred from
     Havok's API). OilCon020's El Grande and its crates lay as one sleeping
     island at velocity 0 (Xenia settle8). That a touch from something
     awake wakes them is inferred from Havok's islands.
   - *What holds them.* The bed is the truck's one body, at friction 0.0 at
     every sample, parked and driven, and PirCon002's jugs crept along it
     while it stood (Xenia cargo4); a fake prop's own friction is 1.0
     (0x82186498; Xenia cargo3). Nothing traced ties goods to the bed.
     Inferred: only its walls and gravity hold them.
   - *What speed they keep.* Not recorded. Inferred from their being free
     bodies on a frictionless bed: their own, until something stops them.
   - *What a crash is, for riders.* The car physics' update keeps the change
     of the vehicle's velocity over one update (0x8218A138, +0x14C) and
     ejects a rider whose seat's `TossSpeedChange` it beats (a Chopper's:
     15 m/s; Xenia: 18.34 and 21.08 m/s threw her). Riders only; whether it
     reaches goods has not been read.
2. **Ours, before**: goods were free bodies as above, and nothing acted on
   them in a crash. On the synthetic truck (flat bed, walls 0.5 m, six 20 kg
   crates) all six stayed in 12 of 24 crashes at 15 m/s and over, and 29 of
   the 37 crates that left went *through* the thin front wall (P10).
3. **Difference**: the report says they should come out. Not known to be a
   difference from the 360.
4. **Likely cause**: not sleep. The crates wake with the truck and ride with
   it (P10's runs), so PR 1386 does not hold them. In the port the bed's
   front wall stops them dead, and with no friction nothing tips them over
   it. Inferred, on the synthetic truck; the reported truck, speed and
   obstacle are not known.
5. **Evidence**: the notes above; the synthetic runs below. The Xenia
   comparison cases have no figures for this:
   `tools/xenia-compare/cases/cargo-parked-truck.json` (a parked load, 20 s
   of video) and `cases/crash-toss.json` (the unloaded Phoenix, its rider)
   are recipes for clips and hold no measured values, so none was used.
6. **Correction** (`crates/m2-engine/src/physics/cargo_crash.rs`), all
   **invented**:
   - When what a loaded vehicle hits changes its velocity across its bed by
     **10 m/s** or more in one update (1/30 s, as for riders), each good
     aboard that was going at least that much faster than the bed is thrown.
     A change along the bed's up (a landing), a blast's push and a velocity
     the game sets don't count.
   - The good keeps the speed it had against the truck. Part of it lifts
     the good inside the walls, slowing under gravity, to rise about 0.25 m
     over the top of the vehicle's own collision (its cab too), never more
     than would send it off at 45 degrees; the rest carries it on. No speed
     against the truck is added; the truck's own rearing up comes on top.
     One held down by a roof stays.
   - In the air it has continuous collision, so it does not pass through
     what the truck hit. That ends when it touches anything but other
     goods, and is off inside a bed's box: with it on, goods pressed on by
     a bed's walls go through them (`Physics::add_cargo`).
   - 10 m/s: over anything measured in rough driving here, under the
     Chopper seat's 15. No figure for goods is known.
   - One log line for each crash of 5 m/s or more (invented, log only),
     whether the load went or stayed:
     `cargo-crash: the <truck>, going <v> m/s, changed by <v> m/s in an
     update: <n> of <n> goods thrown out at <v> m/s, <n> kept; <n> of <n>
     asleep woken (thrown from 10 m/s, invented)`, or `all <n> goods kept`.
   - Under 5 m/s nothing is logged, even if the knock wakes a parked load:
     so gentle a knock is not taken for a crash. The limit is a choice, not
     a finding; driving over the ridges here gave at most 1.3 m/s and the
     gentle bump 2.5 (P10), so it could be lowered to about 3.
   - When goods sleep and wake, their friction and the bed's are unchanged.
7. **Verification** (synthetic only), the truck driven into a wall, 29 runs
   of `loaded_truck_crash_speed_sweep`:

   | Speed at contact | Runs | Thrown out | Through a wall |
   |---|---|---|---|
   | 3.5 to 7.9 m/s | 3 | none | 0 |
   | 10.0 to 24.8 m/s | 26 | all six in every run | 0 |

   In 2 of the 26 one or two crates bounced off the 8 m wall ahead and came
   down on the bed again.
   - `a_crash_at_full_speed_takes_some_goods_off_the_bed`,
     `a_middling_crash_keeps_the_goods_and_says_so`,
     `a_gentle_bump_keeps_goods_loaded_asleep_on_their_bed`,
     `a_car_hitting_a_parked_loaded_truck_wakes_its_goods`.
   - `rough_ground_turns_and_hard_braking_keep_the_goods` (up to 17 m/s, over
     8 cm ridges under one side and then the other; no update changed its
     velocity by more than 1.3 m/s) and
     `a_hard_landing_keeps_the_goods` (off the ground at 9 m/s): every crate
     stays and nothing counts as a crash.
   - `thrown_goods_rise_just_over_the_bed_or_the_cab`: at 12 and 20 m/s,
     over 0.5 m walls and over a panel 2 m above the bed floor, the crates
     peak 0.07 to 0.18 m over the top against the truck, and 0.08 to 0.27 m
     over where it was in the world.
   - `goods_back_on_the_bed_after_a_crash_stay_as_it_drives_on`: thrown
     crates put back on the bed have no continuous collision and stay while
     the truck drives off, past 14 m/s, and brakes.
   - `a_crash_leaves_goods_under_a_roof`, `a_loaded_vehicles_crash_is_one_log_line`.
   - **Play check needed:** load a truck, drive over rough ground, then
     crash hard into a wall. Watch the goods, and keep the `cargo-crash:`,
     `cargo:` and `cargo-off:` lines. On rough ground there should be no
     `cargo-crash:` line saying goods were thrown.
8. **Risk, and what is left**
   - Not run on a real truck's bed or cab, nor with a full load (25 jugs).
   - Goods lost in a crash count as lost to a contract that counts them on
     the bed (PirCon002).
   - Turned over or hit from the side, goods go the way the truck was going
     against its bed; only head-on hits were measured.
   - To settle the original: in Xenia, drive PirCon002's T300 loaded into a
     wall at a known speed and log its goods' positions and velocities for
     2 s; in Ghidra, follow 0x8218A138 past its rider loop.

Where the port differs from the notes: [vehicle-physics.md](../vehicle-physics.md)
and [physics-glue.md](../physics-glue.md) say nothing of loads in a crash,
and [coverage.md](../../coverage.md)'s vehicle row calls the drive ported
without them. This rule is an addition to what those pages map, not a port
of it.
