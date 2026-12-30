# A driver's reticle, its colour from a seat, its lines, and a mounted gun's rate

Evidence levels are those of [the README](../README.md). Playtest
items 31, 32, 50 and 5. The 360's program and its disc's template
database were read; no picture of the original was compared, and the player's
own (PC) template data was not read.

## 1. A reticle for the driver of a gun jeep (item 31)

| | What | Level and source |
|---|---|---|
| Original | In a seat only the weapon the seat names counts as the drawn one | Recovered code: `EvGuiWeaponEquipped_Test` 0x8234F338, `Inventory_GetVehicleWeapon` 0x8228EAE8 |
| Original | With none, the HUD is told the icon 0 and the reticle type `None`, which its script hides the reticle on; the gun's three counts are -1, which its script shows blank | Recovered code: 0x8234F458, 0x8234D030; recovered data: the scripts `MrxGuiHudReticle` and the ammo box's |
| Original | The gun jeeps' and grenade-launcher HMMWVs' `seat_driver` has no `ControllerWeapon`; their `seat_gunner` has one | Recovered data: the 360 disc's template database |
| Ours, before | Any seat of a vehicle with a gun showed the crosshair, the box kept her own gun, and a driver's trigger fired the gunner's machine gun | `crosshair_point`, `feed_guns`, `Combat::step` |
| Ours, now | A seat with no weapon shows no reticle, no gun and no counts, and fires nothing. The gunner's seat is as before | `ParkedVehicle::seat_fires`, `HudState::seat_unarmed` |

**The driver of a gun jeep can no longer fire its roof gun.** That follows from
the same source: the trigger fires the seat's weapon (0x8242E7A0), and that seat
has none. Passengers, too, now see no gun of their own in the box.

Port engineering: a tank's driver keeps the cannon, and a vehicle whose
templates give no mounted weapon that was read keeps the port's stand-in gun
and its reticle.

Log: `hud: aboard, her seat has no weapon: no reticle, no gun in the box`, and
at a pull `seat: no weapon in her seat of the ...: her trigger fires nothing`.

## 2. No red from a seat (item 32)

| | What | Level and source |
|---|---|---|
| Original | One pick of who is under the aim serves on foot and in a seat, along the camera's aim, leaving out her own ride | Recovered code: `PlayerSlot_PickAimTarget` 0x8243B890, 0x8243B250 |
| Original | The standing is -90 below a relation of -33, 90 above 33, else 0; the script colours the reticle red, blue, white | Recovered code: 0x82457AE8, 0x822F08D0, 0x822F0A70 (values at 0x820F8C30, 0x820F8C2C, 0x820F8D04, 0x820F8D08); recovered data: `MrxGuiHudReticle` |
| Ours, before | Nobody was looked for while she was in a vehicle. On foot only a soldier already alert to her was an enemy | `HudState::of`, `target_health` |
| Ours, now | The person on the crosshair's line, past her own vehicle, in a seat too. A soldier of an army that fights her is an enemy before he has noticed her | `Combat::aim_probe_past`, `target_health` |

Inferred: "an army that fights her" (`People::fights_for`) stands for a relation
below -33.

Log: `hud: from her seat, an enemy under the aim (75/75): reticle red`.

## 3. The dot in the middle, the lines at the top edge (item 50)

The dot and circle are one widget and the four short lines are its child, so
the player is right: the lines belong round the dot.

| | What | Level and source |
|---|---|---|
| Original | `Gui.GetReticlePosition` always answers (0, 0.25), and the script takes both the dot's place and the lines' middle from it | Recovered code: 0x8231AAB8; recovered data: `MrxGuiHudReticle` |
| Original | The script reads the lines' middle as it hears `GuiReticleUpdate`, which is sent when one of seven values changes | Recovered data; recovered code: 0x8234E060, 0x8234E7D8 |
| Ours, before | The port moves the reticle to where she aims. The dot was told of each move; the lines only when one of the seven values changed. A loaded gun's spread changes as it fires, an empty one's does not, so the lines stayed at an old place | `Thread::feed` |
| Ours, now | `GuiReticleUpdate` goes with every move, so the lines stay round the dot | `Thread::feed` |

Port engineering: that the port's reticle moves with the aim at all is its own.
In the original's program no sender of `GuiReticlePositionChange` was found, only
its name in the script. Not established: why the lines' old place was the top
edge. The log did not show where the reticle had been.

Log: `hud: the reticle's dot and lines at (0.00, 0.25)`, at each half screen moved.

## 4. The mounted grenade launcher's rate (item 5)

Recovered data, the 360 disc's `WeaponProjectileBase` records. The port's own
counts come from the player's files by the same fields:

| Weapon | Shots a minute | Clip | Reserve |
|---|---|---|---|
| Mounted Grenade Launcher | 200 | 50 | none |
| Mounted Heavy MG (VZ) | 450 | 300 | none |
| Mounted Recoiless Rifle | 40 | 30 | none |

| | What | Level and source |
|---|---|---|
| Original | A mounted gun waits 60 / `RateOfFire` a shot and carries what a frame came late into the next wait, so it keeps its rate at any frame rate | Recovered code: `Gun_ShotLoop` 0x82283A10, `Gun_Update` 0x8227F958 |
| Original | It starts with a full clip and no spare | Recovered code: `WeaponProjectileBase_Activate` 0x823F8D90 |
| Ours, before | The same rate and rounds read from the record, but each wait began anew at the frame of the shot. By calculation: at 30 fps 180 grenades a minute for 200 and 360 machine gun rounds for 450; at 60 fps 200 and 400 | `Combat::manned_fire`, `Combat::mounted_fire` |
| Ours, now | The late time is carried, for the guns she mans and for both mounted weapons of a vehicle's seat, on the fire or the aim button. It is each weapon's own, as in the original (its state's +0x2C): a change of weapon, seat or gun with the button held starts anew | `Combat::manned_step`, `Combat::mounted_fire` |

**Not established: "far slower".** The loss found is a tenth for the grenade
launcher at 30 fps and none at 60, less than the report says. Either the frame
rate was much lower, or the player's own record differs from the 360's, or it
has another cause. The log now tells them apart, at the end of each burst:
`manned: Mounted Grenade Launcher fired 50 rounds in 14.70 s, 200 a minute (its
record: 200), 0 left`.

Port engineering: a vehicle seat's weapon still fires at most once a frame.

## Still open

- Vehicles under the aim: the original takes the standing of the nearest gunner
  or rider, else the vehicle's own (0x822F0AE8). The port knows people on foot
  only, so an enemy's vehicle leaves the reticle white.
- Friends: the original's blue (above 33) is never shown.
- The explosives' count: -1 in any seat in the original (0x8234D030); the port
  goes on telling hers.
- The machine gun a tank's driver fires beside the cannon, and the cannon,
  still wait whole frames.
- PmcCon031's script gives her endless ammunition for its shooting (recovered
  data). In the original an empty mounted gun then reloads at the next pull
  (0x82285548, 0x822853F8, 0x8227F600); the port's stays empty after its clip.

## Tests

- `combat.rs`: `a_mounted_gun_keeps_its_records_rate_at_any_frame_rate`,
  `a_seats_second_weapon_keeps_its_rate_and_saves_up_no_round`,
  `an_emplaced_gun_taken_with_fire_held_saves_up_no_round`,
  `a_gun_jeeps_driver_fires_nothing_and_its_gunner_fires`
- `game.rs`: `a_vehicle_without_a_gun_has_no_crosshair`
- `gamehud.rs`: `a_seat_without_a_weapon_shows_no_reticle_and_no_rounds`,
  `a_soldier_under_the_crosshair_is_told_from_a_vehicles_seat`,
  `the_reticles_lines_move_with_its_dot_when_the_gun_is_empty`,
  `no_red_reticle_is_logged_for_a_seat_without_a_weapon`
- `--mounted-gun-check` now also fires each of the wager's guns till it is empty
  at 30 frames a second, with the player's own records
  (`the_check_fires_each_gun_empty_at_its_rate`). Not yet run on the real files.

Play check: sit at a gun jeep's wheel (no reticle, no shot), then at its gun and
aim at soldiers (red); empty a rifle to 0 / 0 and look round (dot and lines
together); fire a mounted grenade launcher until empty, watching the rate and
the count from 50.
