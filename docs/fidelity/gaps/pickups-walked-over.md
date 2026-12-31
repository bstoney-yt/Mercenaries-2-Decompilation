# Ammunition and supplies are walked over; a prompt and the key are for guns

Behavioral discrepancy, P2 · fixed in code, needs a play check. From the play
test of 2026-12-29 (items 67 and 72, main `81ad223c`): a dropped grenade showed
its icon but no prompt, yet the use key took it; "walking over anything doesn't
pick it up".

**Decision (Brendan, 2026-12-29):** grenades, bullets and rockets are taken by
walking over them, as the 360 code does; a prompt and the use key are only for
guns. For pickups this replaces the choice of the PC way of 2026-10-27, made
from PC footage that shows "Take Ammo" at ammunition boxes. It says nothing of
other PC behavior.

1. **Original** (recovered code unless marked; mapped in
   [kit.md](../kit.md)):
   - The use picker (0x82432F68) goes through the pickups in reach
     (0x82440CB8: under the larger of `Radius` and 1 m, 3D) each frame. The
     first that walking over takes (`Pickup_WalkOver` 0x8228F5E8) is taken.
     Only in a frame without one is a gun offered (0x8228F450).
   - Walking over never takes a pickup with an equipment record (`Type` 2). Of
     the others, one with ammunition records goes when a weapon she carries
     fires one of them; one without always goes. Room is not asked: the
     reserve is topped up to its most (0x82285C98), health to full.
   - A gun is "Equip", or "Take Ammo" when a carried weapon fires its
     ammunition (0x8228FC30), again with no question of room.
   - **Recovered data** (360 templates): the bullet, rocket, grenade, C4 and
     small ammunition boxes hold ammunition records only (the small one a
     health record too), health `Type` 0, cash 5, fuel 6. None has an
     equipment record. Every gun has one.
2. **Ours, before:**
   - Boxes without a health record asked for the key (`mission::offer`), and
     the prompt was left out when she was full, though the key took them.
   - Of what lay in reach the first that she would take *or be offered* was
     picked. A dead soldier's guns are laid down before the box or health he
     leaves, at the same place, so his gun hid those: they were never walked
     over. That fits the report about health; cash and fuel lying alone
     already went by walking over them.
   - Anything lying in reach took the use key, also what the key can't take
     (rockets without a launcher), so it did not reach a vehicle or an
     emplaced gun.
3. **Ours, now** (`pickup_rank` and `offered_gun` in `game.rs`,
   `mission::offer`): what she walks over first, then a gun with its prompt and
   the key, full or not. What she can't use stays and takes no key.
4. **By decision, not the 360 code:** a soldier's own `Grenade (AI)` has an
   equipment record beside its 6 grenades, so the 360 code would never walk
   over it and would ask for the key. Here it is walked over, as every grenade.
5. **Still different:**
   - The port lays down all a dead soldier carries, his grenades too. The one
     place found where the 360's weapon code drops a carried weapon by a
     person's state (0x82280FF8, into 0x8228F170) drops the weapon in use
     alone. That this is his death is **Inferred**; other ways were not
     looked for.
   - In the 360 a box's health record heals even if none of its ammunition is
     hers and it stays lying; here it heals only as it is taken.
   - A record tops up every carried weapon that fires it in the 360, here the
     first.
   - The port ranks a gun she can take nothing from (she carries it and it has
     no ammunition record) last; the 360 offers the first gun of the list.
6. **Verification:** in `game.rs`, each failing without its change:
   `ammunition_and_supplies_are_taken_walking_over_them_full_or_not`,
   `health_under_a_dead_soldiers_gun_is_taken`,
   `a_gun_keeps_its_prompt_and_the_key`,
   `rockets_with_no_launcher_stay_and_take_no_key`; the playtest bot's
   `the_bot_presses_no_key_at_what_is_walked_over`. Made-up templates.
   In the game: `--walk-over-check` (not run yet, no install here).

**Play check:** walk over dropped grenades, bullets, rockets (with a launcher),
health, cash and fuel, hurt and full; stand by a dropped gun, also one like
yours with full ammunition: its prompt shows and only the key takes it.
