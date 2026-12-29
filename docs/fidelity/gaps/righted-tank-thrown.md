# A tank turned back up is thrown (Functional bug, P2)

Found 2026-12-29 by reading, while fixing the delivered tank (PR 1896): a
tank's turret and gun are bodies of their own, and what moves a tank moved
only its hull.

1. **Original**:
   - Setting an object's transform (0x82181D78, the physics actor's +0x84)
     puts its main body there and moves each of its other bodies by what
     that one was moved (**recovered code**: the loop and what it hands on;
     **inferred**: the matrix product 0x82853638 and the body's own
     transform 0x8216FC68, which the export cannot show in full). It is a
     tank's own +0x84 (kind 3, table 0x820C9040; recovered data).
   - Who calls that for a vehicle: **not found**. The scripts'
     `Object.SetPosition` (0x8232F1D8) calls +0x84 only for people (kind 1),
     so it says nothing of a tank's turret.
   - How an overturned vehicle gets back on its wheels: **Unknown**. That
     the player's blow does it is from the owner's play; no code was found
     for it. That righting one takes its turret and gun along as setting its
     transform does is **inferred**.
2. **Ours, before**: `Physics::right_vehicle` (her blow, the cheat menu, the
   autoplay's intent) raised the hull 1.5 m and turned it level, and left the
   turret and gun where they were, lying over. The hinges then pulled the two
   together.
3. **Difference**: the tank is flung about instead of dropping on its tracks.
4. **Likely cause**: that. This fix does not need PR 1896 (one object's
   bodies never meet): the stand-in tank comes up the same with it merged in
   and without, within 0.1 m/s.
5. **Evidence available**: a stand-in tank (32 t, turret, gun), no game data,
   left lying 3 s, or until it was about to come up by itself, and turned up
   still overturned, over the 3 s after:

   | laid over | before: fastest, aside, up | now: fastest, aside, up |
   |---|---|---|
   | 90° | 7 m/s, 9.6 m, 1.2 m | 7 m/s, 0, 0 |
   | -90° | 14 m/s, 1.9 m, 12 m | 7 m/s, 0, 0 |
   | 120° | 17 m/s, 14 m, 15 m | 7 m/s, 0, 0 |
   | -120° | 11 m/s, 25 m, 2.5 m | 7 m/s, 0, 0 |
   | 150° | 45 m/s, 53 m, 0 | 9 m/s, 0, 0 |
   | -170° | 6 m/s, 8.2 m, 1 m | 7 m/s, 0, 0 |

   What is left is the drop itself.
6. **Correction**: `right_vehicle` moves turret and gun with the hull, as
   0x82181D78 does (that it applies to righting: **Inferred**). The
   1.5 m, turning level and putting down at rest are as before: **Invented**.
7. **Verification**: `a_tank_turned_up_takes_its_turret_and_gun_along`,
   `a_tank_turned_up_comes_down_where_it_lay` (`m2-engine`) and
   `an_overturned_tank_comes_up_whole_and_where_it_lay` (`m2-alpha`) fail
   without it. `--right-tank-check` does the same with one of the game's own
   tanks; not run here (no install).
8. **Risk**: none seen for vehicles of one body, which move as before.

Other places that move a whole vehicle:
- `Physics::place_vehicle` has the same fault here; PR 1896 mends it, so it
  is left to that.
- The port's `Object.SetPosition` takes the vehicle out and builds it
  again, turret and gun with it: sound.
- Nothing else in `physics.rs` sets a vehicle's place.

Still open: the stand-in tank made dead level on its roof (180°) hops up to
8.9 m by itself before anyone rights it, with PR 1896's change too. Why, and
whether a real tank does so, was not looked into.
