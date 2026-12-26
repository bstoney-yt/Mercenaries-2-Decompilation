# Cars thrown by a head-on crash (Functional bug, P2)

Refs #1543. Reported from play: a jeep with two soldiers, hit head-on at
about 35 m/s, flew over palm height; her car lost health and spun sideways.
Replaces the notes of draft PR 1673. **Not yet seen in the game**: every
figure here is headless, on made-up cars.

1. **Original:** *Unknown.* Nothing read or measured says how two of its
   cars part in a fast head-on. The report's wish that they slide is no
   measurement either. What is recorded (all recovered code):
   - The fast-mover sweep (0x821A0A78) is filtered to layers 2 to 7
     ([GAPS.md](../GAPS.md#p8)). A car body is on 8, 9 and
     11 (preset 0, 0x82189448; `collision_layers.rs`), so the sweep does not
     meet another car.
   - The physics library has time-of-impact contact points
     (`HkContactMgr_FireToiPointAdded` 0x82645CD0,
     [contact-dispatch-and-soft-contacts.md](../contact-dispatch-and-soft-contacts.md)).
     Whether two cars get them is not read.
   - The car's contact listener (0x8219B038) starts the PIT timer and
     applies no push.
   - The 360 steps physics at about 60 Hz (0x82152E20,
     [physics-frame.md](../physics-frame.md)), so it does not avoid deep
     meetings by shorter steps (Inferred).
2. **Ours, before:** two cars at 35 m/s each close 1.17 m in a step. Rapier
   first found the hulls well inside each other, where the shortest way out
   of a sloped hull is up, and threw one car.
3. **Difference:** the most either car's origin rose, metres, the rule off
   and on, over 6 starting gaps and 3 s from the hit, both coasting
   (measured with PR 1792 merged). Speeds are as sent; the cars slow a
   little before they meet.

   | Head-on, jeep-shaped hulls | Off line | Off | On |
   |---|---|---|---|
   | 17.75 m/s each | 0 / 0.9 / 1.6 m | 14.8 / 7.8 / 2.7 | 0.00 / 0.00 / 0.00 |
   | 25 m/s each | 0 / 0.9 / 1.6 m | 23.8 / 10.8 / 6.2 | 0.00 / 0.00 / 0.00 |
   | **35 m/s each** | 0 / 0.9 / 1.6 m | **33.3 / 20.3 / 3.6** | **0.01 / 0.00 / 0.00** |
   | 55 m/s each | 0 / 0.9 / 1.6 m | 56.2 / 34.0 / 3.1 | 0.29 / 0.20 / 0.15 |
   | 35 and 10 m/s | 0 / 0.9 / 1.6 m | 19.1 / 11.0 / 2.6 | 0.00 / 0.00 / 0.00 |
   | 35 m/s each, 30 degrees off straight | 0 / 0.9 m | 19.0 / 0.00 | 0.02 / 0.64 |
   | A tall one of 4 times the mass, 13 m/s each | 0 / 0.9 m | 7.0 / 4.0 | 0.00 / 0.00 |
   | The same, 35 m/s each | 0 m | 22.5 | 0.64 |

   Square at 35 m/s each, both now stop where they meet, turned 13 degrees
   half a second later (53 with the rule off). Off line they still spin
   round, as without the rule.
4. **Likely cause:** established in the port, as in 2.
5. **Correction** (**Invented**, `crates/m2-engine/src/physics.rs`,
   `Physics::watch_for_crashes`): two wheeled vehicles that drive at each
   other (within 45 degrees of straight), both faster than 5 m/s, closing at
   over 22 m/s, and whose hulls will meet within two steps, are a crash for
   0.5 s.
   - Their contact is looked for up to 2 m ahead (Rapier's soft CCD), so
     they meet face to face. Without this one rose 3.8 m at 35 m/s each.
   - It pushes once, at the middle of the faces that meet
     (`meet_in_the_middle`). Rapier drops all but the nearest corner of a
     contact seen from so far, and square hits spun both cars by 105 to 178
     degrees.
   - The push is taken level with the ground they stand on, unless one is
     on top of the other (`level_push`). It helps least: 0.62 m without it,
     0.36 m with it, in the worst case measured at 35 m/s.

   Why 22 m/s: the tall vehicle is thrown when sent at 26 m/s closing and
   not at 24, two jeeps from 34. Jeeps closing at 28 to 32 m/s in line,
   which threw nobody before, rise no higher with it. One case does: at 30
   degrees off straight and 0.9 m aside (table).
6. **What else changes:**
   - **Ramming is the same to the last bit** with the rule on and off: from
     behind (35 into 8, 40 into 12, 30 into 10 m/s), in the side (35 into 10
     and 20, 25 into 25), a standing car, and a slow head-on. So are near
     misses, and a wall met beside an oncoming car.
   - **A head-on crash hurts more.** Crash damage goes by the closing speed
     along the contact's normal (`vehicle_crashes`,
     `crates/m2-alpha/src/combat.rs`; from the 360 code, 0x82162BB8). The
     normal used to point up, so a 70 m/s crash could be felt as 22.8 m/s;
     now as over 60. The damage rule itself is untouched.
7. **Still open:**
   - **Both throttles held after a square hit: not met.** Issue 1543 asks
     for a short hop at most. The first second is flat, then the jeeps rear
     up against each other: 2.4 m within 3 s at 35 m/s each here, 3.0 m in a
     review's run (34.6 m with the rule off). With one throttle held it is
     0.22 m, half a car off line 0.01 m. The hit does not cause it: the same
     jeeps rear 3.4 m from a standstill nose to nose, and one rears 2.3 m
     and turns over against a wall. The drive's push goes in at the ground
     and the obstacle answers higher up. It can happen in play: the traffic
     driver (`traffic.rs`) reads no contact with another vehicle, so nothing
     found there lets go of the throttle at a crash. Whether the original's
     cars rear so is Unknown.
   - **Rear-ends and crossings at the highest speeds still throw a car**, as
     before: 45 m/s into the back of one at 10 rises 14.4 m, two crossing at
     35 m/s up to 26 m. Left alone, as ramming was to stay unchanged.
   - Two cars passing within Rapier's 0.1 m contact tolerance still catch
     each other, as before.
   - Tanks, boats and helicopters are left out.
8. **To replace the stand-in:** read the collision quality of the vehicles'
   bodies and the time-of-impact path, or record a head-on in Xenia (both
   cars' heights and speeds, the contact normals).

## Tests

`m2-engine` `physics.rs`, synthetic only; the rule can be switched off in
them (`Crashing::off`).

- The throw: `jeeps_meeting_head_on_at_speed_stay_on_the_ground`,
  `jeeps_meeting_off_line_at_speed_stay_on_the_ground`,
  `jeeps_meeting_at_full_throttle_are_not_thrown_by_the_hit` (the first
  second), `a_tall_heavy_vehicle_met_head_on_throws_nobody`.
- The spin and the damage:
  `a_square_head_on_stops_both_cars_without_a_spin`,
  `a_head_on_crash_is_felt_at_its_closing_speed`.
- What stays as it was: `ramming_is_as_it_was_without_the_crash_rule`,
  `only_a_fast_meeting_of_two_moving_cars_is_a_crash`,
  `a_car_beside_an_oncoming_one_meets_a_wall_as_it_did`,
  `a_jeep_driven_into_a_standing_one_at_speed_stays_on_the_ground`.
- The open rearing:
  `jeeps_held_at_full_throttle_after_a_square_hit_still_rear_up`.
- The levelling: `a_crash_on_a_hill_is_levelled_along_the_hill`,
  `crashing_cars_push_level_unless_one_is_on_top`.

## Play check

Drive a jeep head-on into an oncoming one at road speed: once square, once
half a car off line, once letting go of the throttle at the hit and once
holding it. Watch how high each goes, and how much health each loses. Then
ram a parked car and take a ramp: both should feel as before.
