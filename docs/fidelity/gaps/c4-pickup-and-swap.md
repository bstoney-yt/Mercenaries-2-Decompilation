# C4 could not be picked up, nor swapped to with none left

Functional bug · fixed in code, needs a play check. From the play test of
2026-12-24, on a roof in OilCon002. The mapped notes are
[kit.md](../kit.md) (inventory, pickups, thrown items),
[round-pool-and-seekers.md](../round-pool-and-seekers.md) (secondary slot) and
[hud.md](../hud.md) (explosives box). Neither the game's data nor the 360
program was at hand for this fix: the addresses are those the notes and the
code already cite, and the pickups' records are read from the play log.

## The C4 crate

- **Original (recovered code):** walking over a pickup (`Pickup_WalkOver`
  0x8228F5E8) gives each ammunition record to the first weapon she carries
  that fires it (0x82285C98), with no test of room or of what is left. C4 is
  such a weapon (`WeaponThrown`), in her list whatever its reserve.
  **Recovered data:** the heroes' templates hand them grenades and C4, and
  the sickbay's scripts Pistol, Grenade and C4.
- **Ours, before:** `Combat::refill` tried her rifle, her launcher and her
  grenades only. No C4 or mine record ever matched, so `Ammo Pickup (1xC4)`
  (records: grenades 0, C4 1) stayed lying.
- **Ours, now:** the C4 and the mines take their records too, while they are
  among her weapons, up to `MaxAmmoReserve`. A loadout that names weapons but
  no C4 still refuses the crate.
- **The log's "full at 0 of 9"** was only wording: the grenade record's amount
  is 0. It now says that the record gives none.

## The swap

- **Ours, before:** the switch looked for an explosive with a count over 0.
  With none of either it stayed on the grenades. With C4 chosen, the HUD was
  still sent the grenade's icon.
- **Ours, now:** it goes to the next thrown weapon she carries, with any left
  or none, and the HUD gets that weapon's `WeaponUI` icon (the event is
  0x8234F458, recovered code). At 0 nothing is thrown (`Thrown_SpawnInHand`
  0x8227F1C8, recovered code).
- **Inferred:** that the original's switch ignores the count. The secondary in
  use and the stowed one (+0x04, +0x10) are weapons, and no traced inventory
  move reads a reserve; the player remembers it so. The button's own code is
  **Unknown**.
- **Invented:** no switch between grabbing an explosive and throwing it.

## What was right

- The rocket bag's five records are all for launchers. She had none, so
  0x8228F5E8 leaves it lying, and so does the port.
- Grenades at 0 could be picked up: the same log has her take 6, then reach 9.
  None she could reach lay on that roof.

## Still different

- **Invented:** when the scripts' loadout is empty, she has grenades and C4, as
  she has the carbine. This play test's loaded save gave an empty one.
  **Unknown:** whether the save or the port lost her weapons, and what the 360
  would do. The scripts' own inventory stays empty then, so what she picks up
  is not kept in a save.
- **Invented:** she always carries grenades, even when a loadout leaves them
  out: the port cannot take up a thrown weapon lying there as a weapon.
- No longer: ammunition boxes asked for the use key, from PC footage (decided
  2026-10-27), without a prompt when she was full. Brendan decided on
  2026-12-29 that they are walked over, as in the 360 code:
  [pickups-walked-over.md](pickups-walked-over.md).
- Which of grenades and C4 is up first after a loadout: the port starts with
  the grenades (not traced).

## Verification

Synthetic data only, both failing without the fix:
`a_c4_crate_is_taken_with_no_c4_left_and_rockets_are_not` (`game.rs`) and
`she_switches_between_grenades_and_c4_with_none_and_throws_each` (`combat.rs`).

**Play check:** with no C4, walk over a C4 crate; switch between
grenades and C4 and watch the icon and count; throw each; pick up grenades
at 0. To settle the switch, trace the code that reads its button (0xB422F25E)
on foot.
