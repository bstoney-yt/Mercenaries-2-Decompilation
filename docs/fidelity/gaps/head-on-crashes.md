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
3. **Difference:** the most either car's origin rose, metres, over 12
   starting gaps; both coasting, 3 s after they met:

   | Two jeep-shaped hulls | Off line | Before | After |
   |---|---|---|---|
   | 17.75 m/s each (35.5 closing) | 0 / 0.9 / 1.6 m | 14.6 / 7.9 / 2.7 | 0.19 / 0.13 / 0.05 |
   | 25 m/s each | 0 / 0.9 / 1.6 m | 23.5 / 16.8 / 7.0 | 0.00 / 0.00 / 0.00 |
   | **35 m/s each** | 0 / 0.9 / 1.6 m | **33.7 / 22.3 / 3.6** | **0.00 / 0.00 / 0.00** |
   | 55 m/s each | 0 / 0.9 / 1.6 m | 56.0 / 37.8 / 3.1 | 0.02 / 0.02 / 0.01 |
   | 35 and 10 m/s | 0 / 0.9 / 1.6 m | 20.1 / 11.6 / 2.6 | 0.31 / 0.30 / 0.20 |
   | 25 m/s each, along slopes of 5 to 20 degrees | 0 / 0.9 m | 22.8-23.7 / 11.9-13.3 | up to 0.25 |
   | Box-shaped cars, 35 m/s each | 0 / 0.9 m | 3.8 / 2.7 | 0.79 / 0.00 |
   | 35 m/s each, crossing at a right angle | - | 26.4 | 1.51 |

   A car driven into a standing one was never thrown (0.34 m at most, up to
   55 m/s), nor were two closing at 34 m/s or less.
4. **Likely cause:** established in the port, as in 2.
5. **Correction** (**Invented**, `crates/m2-engine/src/physics.rs`,
   `Physics::watch_for_crashes`): two wheeled vehicles that both move faster
   than 5 m/s, close at over 25 m/s and whose hulls will meet within two
   steps are a crash for 0.5 s.
   - Their contact is looked for up to 2 m ahead (Rapier's soft CCD), so
     they meet face to face.
   - The push between them is taken level, along the ground they stand on,
     unless one is on top of the other (`level_push`).

   Neither half is enough alone at 35 m/s: 11.8 m with only the look ahead,
   3.6 m with only the levelling.
6. **What else changes:**
   - **Unchanged to the last digit measured:** ramming a standing car from
     behind or in the side at 6 to 35 m/s, near misses, and a kerb, a ramp
     and a wall met beside an oncoming car. The rule is not in force there.
     PR 1673's version was in force near any oncoming car: it changed how a
     car met an unrelated wall, and how ramming shared out the speed.
   - **A head-on crash hurts more.** Crash damage goes by the closing speed
     along the contact's normal (`vehicle_crashes`,
     `crates/m2-alpha/src/combat.rs`; from the 360 code, 0x82162BB8). The
     normal used to point up, so a 70 m/s crash could be felt as 22.8 m/s;
     now as over 60. The damage rule itself is untouched.
7. **Still open:**
   - **Throttle held after a square hit.** With both drivers holding it, the
     first second is flat (0.00 m), but then the jeeps rear up against each
     other: 2.4 m within 3 s (34.3 m before). It is not the hit: the same
     jeeps rear 3.4 m from a standstill nose to nose, and one rears 2.3 m
     and turns over against a wall. Whether the original's cars do is
     Unknown.
   - Two cars passing within Rapier's 0.1 m contact tolerance still catch
     each other, as before.
   - Tanks, boats and helicopters are left out.
8. **To replace the stand-in:** read the collision quality of the vehicles'
   bodies and the time-of-impact path, or record a head-on in Xenia (both
   cars' heights and speeds, the contact normals).

## Tests

`m2-engine` `physics.rs`, synthetic only. These fail without the rule:
`jeeps_meeting_head_on_at_speed_stay_on_the_ground`,
`jeeps_meeting_off_line_at_speed_stay_on_the_ground`,
`jeeps_meeting_at_full_throttle_are_not_thrown_by_the_hit` (the first second),
`a_head_on_crash_is_felt_at_its_closing_speed`,
`only_a_fast_meeting_of_two_moving_cars_is_a_crash`. Guards:
`a_jeep_driven_into_a_standing_one_at_speed_stays_on_the_ground`,
`a_car_beside_an_oncoming_one_meets_a_wall_as_it_did`,
`a_crash_on_a_hill_is_levelled_along_the_hill`,
`crashing_cars_push_level_unless_one_is_on_top`.

## Play check

Drive a jeep head-on into an oncoming one at road speed: once square, once
half a car off line, once letting go of the throttle at the hit and once
holding it. Watch how high each goes, and how much health each loses. Then
ram a parked car and take a ramp: both should feel as before.
