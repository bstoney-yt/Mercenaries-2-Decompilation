# A delivered tank is thrown off its cable (Functional bug, P2)

Bot night of 2026-12-29, main c02867c6, VzaCon001: the AMX30 the Mi-26
brings after the second gate was made at y 54.9 and hooked at 56.7, hit a
palm at 41 m/s within about a second, a rock at 75 and a tree at 239 m/s,
came off its cable and sank. What happens to a helicopter that has lost its
load is another matter (PR 1893).

1. **Original** (recovered code):
   - Setting an object's transform (0x82181D78, the physics actor's +0x84)
     puts its main body there and moves each of its other bodies by what
     that one was moved.
   - Two bodies of one object never meet: the world's pair filter
     (0x824CD1A0) refuses two that share a system group other than 0. Each
     object takes groups of its own as it is set up (0x8216C428), and its
     bodies the one their record picks (0 on 16,077 of the install's
     16,088, recovered data). **Inferred:** that the AMX30's hull, turret
     and gun are among those; their records were not looked at one by one.
   - Hooking (0x82195E58) moves nothing. Bringing the load to the hook is
     the port's own (`winches.rs` `attach_under`, **Invented**).
2. **Ours, before:**
   - `Physics::place_vehicle` moved only the hull. The turret and gun,
     bodies of their own, stayed 1.8 m below (the log's figure), in the
     stand-in with the gun inside the hull; the AMX30's own shapes were not
     looked at.
   - The gun met the hull. `change_masses_at_cars`, which corrects a car's
     contact with a loose body after each step, took the gun for one and
     sent hull and gun the same way: speed from nothing, each step they met.
3. **Difference**: the tank is flung away and never arrives.
4. **Likely cause**: those two together. Neither first guess: the
   stand-in tank reached 86 m/s in half a second falling free, on no cable
   and 40 m from any helicopter; on the cable it was at 57 m/s with 0.9 m
   still slack.
5. **Evidence available**: stand-in tank (32 t, turret, gun) and helicopter,
   no game data. The hull's fastest, m/s:

   | | made at the hook | made 1.8 m under it |
   |---|---|---|
   | before | 13 | 58 |
   | before, without a gun body | 13 | 13 |
   | now | 13 | 13 |

   Hull and gun are the only contact while it speeds up. With the contact
   correction alone turned off, the hull falls as it should.
   Not reproduced: the log's 75 and 239 m/s later on, after it had hit
   things. They are taken for the same fault, not shown to be.
6. **Correction**: `place_vehicle` moves turret and gun with the hull, and a
   vehicle's hull, turret and gun share a system group, a wreck's too (an
   object keeps its groups through rebuilds, 0x8216C428). That all of them are
   put down at rest is the port's own.
7. **Verification**: `a_tank_put_somewhere_takes_its_turret_and_gun_along`,
   `a_gun_inside_its_own_hull_does_not_drive_the_tank`,
   `a_gun_inside_its_own_wreck_does_not_drive_it` (`m2-engine`) and
   `a_tank_brought_up_to_the_hook_goes_no_faster_than_one_made_at_it`
   (`m2-alpha`) fail without it. `--slung-tank-check --vehicle AMX30` does
   the same with the game's tank; not run here (no install).
8. **Risk**: a gun turned down into its own hull now goes through it, as the
   filter has it. Still open: `Physics::right_vehicle` (the key that rights
   an overturned vehicle) also moves only the hull.
