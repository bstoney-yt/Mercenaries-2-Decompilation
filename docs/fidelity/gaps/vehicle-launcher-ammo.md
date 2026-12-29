# Vehicle launchers never ran out

Behavioral discrepancy · P2 · changed in code, needs a play check. Row 11 of
section 4a in [mapped-vs-playable.md](../../mapped-vs-playable.md), and the
"Mounted weapons' rounds" entry of [GAPS.md](../GAPS.md), which this note
replaces: how a vehicle's launcher refills is decoded now.

## Original

Level: **Recovered** where an address stands, read in the 360 program on
2026-12-28; **recovered data** for the weapon records, read in the 360
`vz.wad` the same day.

- **What it holds.** Every weapon linked to a vehicle is an object with a clip
  of its own. It is made with its clip full (`iClipSize`) and no spare clip,
  whatever its `MaxAmmoReserve` (`WeaponProjectileBase_Activate` 0x823F8D90).
- **Pods.** `WeaponCoupling` chains weapons on one vehicle
  (`Vehicle_CoupleWeapons` 0x823FA280). A chain of kind 1 fires one weapon a
  shot, each in turn (0x82283A10); one of kind 0 fires all at each shot. By
  the records the chains of kind 0 are all of fast guns with 300 rounds or
  more, and each launcher chain is of kind 1 with the same clip in all its
  pods, so it holds the clips' sum. On 11 vehicle templates the coupled links
  were not matched to a weapon, so those chains are not known.
- **Use.** A shot takes one round of that weapon's clip (`Gun_ShotLoop`
  0x82283A10). An empty weapon cannot fire (`Weapon_CanUse` 0x822836A8).
- **Reload.** A pull on an empty weapon reloads it at once, with those coupled
  to it (0x8242E7A0, 0x82285548, 0x822853F8), only if there is something to
  load: a spare clip, a `MaxAmmoReserve` of -1, or a user in the endless set
  0x83657F28 (0x8227F600). By the records no weapon linked to a vehicle has
  -1. So in the player's hands an empty launcher stays empty. **Inferred:**
  that she is not in that set by default. She is put there by
  `Object.SetInfiniteAmmo` (0x823305F0) or by a flag as she is attached to her
  character (0x8243CBC8), and on foot her reloads, which ask the same set
  (0x82285118), do use up clips.
- **Refill.** 0x82285AF8 fills the clip of every weapon linked to a vehicle.
  It is called when the vehicle takes an ammunition pickup
  (`Pickup_VehicleTake` 0x82290430) and by `Vehicle.RestoreAmmo` (0x82348A98).
- **HUD.** It shows the clips of the seat's weapon and all coupled to it,
  added up (0x8234D030).

Clips by the records: most missile pods hold 1 (up to 8 pods in a chain),
others 2 to 8; the fast rocket pods 6 to 32 (most often 19, in pairs); the
mounted grenade launcher 50.

## Ours

| Before | Now |
|---|---|
| Only mounted bullet guns used rounds (`counts_rounds`); launchers, missile pods and cannons other than a tank's fired without end | Every mounted weapon with a clip does |
| The gun box showed a launcher's pods full for ever | It counts down (`seat_gun`) |
| A chain of guns held one gun's clip | It holds the clips' sum (`rounds_of`) |
| Two weapons of one template on a vehicle shared one count | Each set of hardpoints has its own count |
| An ammunition pickup refilled cannon and guns | It refills the launchers too (`rearm`, unchanged) |
| With the infinite ammo cheat a dry mounted gun stayed dry | Her next pull reloads it, and it fires in the frame after (`reload_mount`) |

AI crews and pilots are unchanged: they had clips and reloads already
(`m2_engine::weapons::AiClip`).

## Not ported

- **Rate of a chain.** The 360 waits the weapon's gap divided by the number of
  weapons in a kind 1 chain (0x82283A10, 0x823FA280), so two pods fire twice
  as fast as one. Ours waits the whole gap.
- **Kind 0 chains** (pairs of machine guns) fire together. Ours fire in turn,
  so the pair lasts twice as many shots as on the 360.
- A weapon's clip is the object's on the 360, whoever fires it. Ours keeps the
  AI's count and hers apart, so a vehicle taken from its crew is full.
- A weapon is made anew when its vehicle wakes (0x823F8D90). Whether its
  rounds are kept through hibernation was not traced.
- The dry-fire message at a pull on an empty weapon (0x8242E7A0).
- `Vehicle.RestoreAmmo` still does nothing: no script of the game calls it.
- `Object.SetInfiniteAmmo` from a script acts on her own weapons, not on a
  vehicle's. The infinite ammo cheat does not reload a tank's cannon or the
  machine gun its driver fires.
- The bomb bay of the port's own tilt-rotor has no count (invented vehicle).

## Compared with the original

Compared by reading the program and its records only. No recorded run shows a
vehicle's launcher, and none was measured.

## Verification

- `m2-alpha` `combat.rs`:
  `a_helicopters_pods_hold_a_clip_each_and_stay_empty_until_rearmed`,
  `endless_ammunition_reloads_a_vehicles_launcher_at_the_next_pull`,
  `the_gunner_seat_counts_its_guns_rounds_and_stops_when_dry`
- `m2-alpha` `cheats.rs`:
  `infinite_ammo_reaches_a_vehicles_weapons_while_it_is_on`
- `m2-alpha` `gamehud.rs`:
  `the_gun_box_shows_the_vehicles_weapon_aboard_and_hers_after`
- `m2-engine` `weapons.rs`:
  `her_mounted_weapons_with_a_clip_count_their_rounds`

**Play check.** In an armed helicopter, choose the rockets and hold fire until
they stop. The gun box should count down to 0 and nothing more should fire.
Then fly to an ammunition crate a vehicle can take: the box should be full
again and the rockets fire.
