# A helicopter's rockets: wrong gun box, never seen, fired straight ahead

Functional bug · P2 · changed in code, needs a play check. From the play of
2026-12-24 in an `Alouette3` Superiority attack helicopter (#1747).

The addresses below were traced in earlier rounds and are taken from the notes
named beside them. Neither the 360 program nor the game's data was at hand, so
nothing was read in them again, and this helicopter's own records (its mounts,
its turret, its rocket's `ModelName` and `GravityScale`) were not seen.

## Original (recovered code, from the notes)

- **Gun box.** In a seat, the seat's weapon counts as the drawn one, whatever
  it fires (`EvGuiWeaponEquipped_Test` 0x8234F338, `Inventory_GetVehicleWeapon`
  0x8228EAE8). Its count is its clip and those of the weapons linked to it
  (0x8234D030; [hud.md](../hud.md)).
- **Aim.** The player's rounds are turned at the muzzle to pass through the
  camera's aim point (`Projectile_Launch` 0x82298208;
  [weapons.md](../weapons.md), "Launch"). The mark that makes a gun the
  player's is put on a vehicle's gun too (0x82286078, from the seat control
  0x8242E380). So the rockets make for the crosshair. That this holds for a
  helicopter's pods with no limit on the angle is **inferred**: the notes name
  none for the player (`MaxAimAngleAi` is the AI's).
- **Look.** A round is seen as its template's `ModelName` (recovered data).
  Its trail comes with its own template, as the `RPG Rocket`'s does
  (**inferred** for other rockets from that one).

## Ours, before: three causes

1. **Gun box.** `HudState::of` (`gamehud.rs`) took the seat's weapon only if
   its rounds are counted down (`ParkedVehicle::seat_rounds`). Rocket pods are
   not (`weapons::counts_rounds`), so the box fell back to the gun in her
   hands. Shown by the code.
   The log misled as well: `hud: the gun box shows ..` named her own rifle at
   each change, aboard or not, even with a vehicle's gun in the box. So those
   lines do not prove what the box showed for the machine gun. The same line
   after getting out is right: the box is given her own gun again.
2. **Rockets not seen.** Two paths, both in `combat.rs`:
   - A mounted rocket was launched with no model or template of its own: the
     RPG's rocket and trail stood in (`Projectile::Rocket`), or, for one with a
     `GravityScale`, a 40 mm grenade with no trail (`Projectile::Round`).
   - A helicopter whose model has a turret counted as having a tank's cannon
     when its slowest weapon fires under 120 a minute (`VehicleSpec::cannon`).
     Its rockets then left as shells: no trail, and nothing drawn at all when
     the round names no model or it is not loaded.
3. **Straight ahead.** On that same cannon path a shell goes along the turret's
   barrel unless the crosshair is within 0.06 rad of it (`LAID`, invented). So
   near the nose they hit where aimed, and to the side they went straight.

Causes 2 and 3 share the cannon rule **if** this helicopter takes that path.
That is **inferred**: it fits both of the player's reports and the missing
trail line, but only the new launch line can show it.

No launch line appeared because the only one was for the first mounted shot of
the whole session, whoever fired it.

## Correction

- The gun box shows the seat's weapon by its own `WeaponUI` and template name,
  counted or not (`seat_gun`, `ParkedVehicle::seat_mount`). Pods show all their
  clips full, since the port never empties them (as before; how the 360
  refills them is not decoded). A weapon with no `WeaponUI` leaves the box on
  her own gun and is logged.
- A helicopter whose driver's seat has mounts has no cannon: its rockets leave
  their own hardpoints, for the crosshair.
- A mounted rocket or lobbed round carries its template and model (`Look`): it
  is drawn as that model where it has loaded (else the old stand-in), with the
  effects of its own template held on it, one trail to each round.
- A line at each of her launches (`vehicle launch N: ..`): weapon, flight kind,
  hardpoint, ammunition, model and whether it is loaded, and whether it goes
  for the crosshair or along a barrel.

This reaches past helicopters: every vehicle's mounted launcher, hers and the
AI's, now shows its own round, and gunners' launchers show in the gun box.

## Verification

- `gamehud.rs` `the_gun_box_shows_the_vehicles_weapon_aboard_and_hers_after`
- `combat.rs` `a_helicopters_rockets_are_seen_and_make_for_the_crosshair`

Both use a made-up helicopter, not the game's.

## Unproven, and what is left

- Which path the real helicopter took, and whether its rocket names a model and
  a trail. If its template has no effects, no trail shows now where the RPG's
  did; the log then says `particles: <id> -> 0 effects`.
- A pod on a turret that her seat aims still fires along the barrel until it is
  laid on the crosshair (`LAID`, invented); the notes name no such rule. The
  launch line says so when it happens.
- A rocket with a `GravityScale` is lobbed to land on the crosshair's point and
  does not wobble by its `FlightNoise`. The 360 has one flight for all rounds.
- Emplaced launchers still use the RPG rocket's look.

**Play check.** In an armed helicopter, best the Superiority Alouette: fire a
few rockets at something straight ahead, then at something well to the side of
the nose; press the weapon switch, fire the other gun, switch back; get out.
The box should show the pods, the machine gun, then her own gun; the rockets
should be seen with smoke and go to the crosshair. Keep the log lines starting
`vehicle: `, `vehicle launch`, `vehicle fire:`, `hud: aboard`,
`hud: the gun box shows`, `particles: ` and `hand weapons from the templates`.
