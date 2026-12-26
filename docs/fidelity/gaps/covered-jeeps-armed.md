# Covered jeeps carried a gun

Seen in play 2026-12-24 (build-20261224-f7e9276): every jeep carried a
machine gun, the one delivered in the Carmona rescue (VzaCon001) too.

Class: Functional bug. Priority: P1. **Unverified candidate:** made from the
code and the mapped notes, tested on synthetic templates only. No game data
was at hand, and nobody has read whether the soft-top templates link a weapon
of their own. If they do, this does not disarm them.

## Original

| Claim | Level | Source |
|---|---|---|
| A spawned template gets its own `PhysicalLink` children | Recovered code | 0x82408C30, [particles.md](../particles.md) |
| So a vehicle's weapons are its own template's links, never another template's of its model | Inferred | the row above; no borrowing is recorded in the notes, but none was looked for |
| In a vehicle the reticle is given a place only while the player uses a seat's weapon | Recovered code | 0x8234E060, [hud.md](../hud.md) |
| The HUD and the trigger take the weapon of the seat she is in | Recovered code | 0x8234F338, [hud.md](../hud.md); 0x8242E7A0, [vehicle-weapons.md](../vehicle-weapons.md) |
| Soft-top M151 templates put their gun-mount frame in a state that shows nothing | Recovered data | noted at `part_states`, `crates/m2-engine/src/hijack.rs`; not read again |
| The island's M151 Softtop has no gunner's entrance | Recovered data | noted at the seat check, `crates/m2-alpha/src/main.rs`; not read again |
| What the soft-top templates link | **Unknown** | the template database |

The mapped notes ([vehicle-weapons.md](../vehicle-weapons.md),
[turrets-and-lights.md](../turrets-and-lights.md)) do not say which vehicle
templates have weapons, and [coverage.md](../../coverage.md) lists nothing on
it.

## Where the port differed

| Port before | Now | Level |
|---|---|---|
| A template with no weapon link took the armament of another on its model | A label that names a template has that template's own weapons, or none (`Templates::arming`, `world.rs`) | Inferred |
| A label naming no template (a texture's, `vz_veh_truck_M151`) took any variant's armament | It still takes one, but not where a variant has neither a weapon nor a seat those weapons are fired from | Invented: the original has no such vehicle |
| A vehicle with a muzzle and no weapon fired the port's stand-in machine gun | It fires nothing if templates were read for it. One no template describes keeps the stand-in | Inferred; the stand-in is Invented |
| Tuning borrowed from the model could bring a main gun with it | `Templates::arm` drops a main gun that is not the label's own | Inferred |
| Crosshair in anything with a muzzle | Only with a gun to fire (`VehicleSpec::has_gun`) | Inferred from 0x8234E060 |

The likely cause is that borrowing: the soft-top and gun M151s share a model.

**The fallback could disarm a whole model.** The first version of this change
(PR 1701) armed a texture's label only if *every* variant of the model was
armed, so one variant without an armament entry took the cannon and machine
gun from every tank so labelled. Now a bare variant counts against the guns
only if it lacks the seats they are fired from. Every variant has a driver's
seat, so a tank keeps its guns; a jeep's gun is its gunner's.

## Still different

- The 360 goes by her *seat's* weapon; the port shows the crosshair in any
  seat of a vehicle with a gun, so to a gun jeep's driver too, who can also
  fire the gunner's gun where the model has a muzzle. Not changed.
- A tank asked for by a template's name that links no weapon has none now,
  cannon included. That follows the inference above, and also happens if the
  port fails to read a link. The log line names such a template as refused.
- If a jeep's gun turns out to be fired from the driver's seat, or a soft-top
  has the gunner's seat, a jeep under a texture's label is still armed.
- The mount a player *sees* is hidden apart from this, by `dress`
  (`crates/m2-alpha/src/hijack.rs`): by label, so a jeep under a texture's
  label hides nothing, and once per place and model, so a vehicle loaded
  again into its old place may show it. Whether that was what was seen in
  play is open.

## What the log says

Once for each vehicle model and label, the first time she sits in one:

```text
armament: <label> (model <hash>): template <name (id)>; given its template's own; mounts [...], main gun <name>; gun and crosshair: yes
armament: <label> (model <hash>): template <name (id)>; refused, its template links no weapon (its model's templates armed: [...], not: [...]); mounts [], main gun none; gun and crosshair: no
```

By label as well as model, since a soft-top and a gun jeep share a model.

## Play check

Take a covered jeep, a gun jeep and a tank. For each: is a gun seen, does the
crosshair show, do fire and aim shoot? Expected: the covered jeep none of
them; the gun jeep its gun; the tank its cannon and machine gun. Take a parked
one and one the contract delivers. Keep the `armament:` lines.

## Tests

Synthetic templates only.

- `m2-engine` `world.rs`: `a_vehicle_has_only_the_guns_its_own_template_links`,
  `one_variant_without_weapons_disarms_no_tank`
- `m2-alpha` `combat.rs`:
  `a_vehicle_whose_template_links_no_weapon_fires_no_stand_in`,
  `a_jeep_fires_no_gun_borrowed_with_its_models_tuning`
- `m2-alpha` `game.rs`: `a_vehicle_without_a_gun_has_no_crosshair` (the
  function the HUD's aim point comes from), `the_log_names_a_vehicles_guns_once`
- `m2-alpha` `mission.rs`: `a_soft_top_asked_for_is_not_armed_as_the_gun_jeep`
