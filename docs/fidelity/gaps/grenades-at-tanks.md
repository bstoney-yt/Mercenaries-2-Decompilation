# Soldiers threw hand grenades at tanks, helicopters and boats

Class: Behavioral discrepancy. Priority: P2. Found by reading, in the study
of why `--watched-disguise-check` failed (1 January 2027).

## Original

Recovered code, read in the 360 program, unless marked:

| Claim | Source |
|---|---|
| The grenade gate asks what the target is: a person passes, a vehicle passes only if it is of the car class, all else is refused | 0x822C6B78, the vehicle test 0x822CB190 |
| The class is that of the target's physics: kind 1 a person, 2 a car, 3 a tank, 4 a helicopter, 10 a boat | `Stimulus_Refresh` 0x822F4178; the kinds, [vehicle-physics.md](../vehicle-physics.md) |
| The gate is asked from fighting standing, leaning out and popping up, and nowhere else | 0x822C53F8, 0x822C5E38, 0x822C6398 |
| A vehicle's record takes the feeling towards its driver, so a vehicle a player drives is a target itself | 0x822DF988 |
| Once it passes, he aims 1.5 m lower at a person than at a car | 0x822C6B78, 0x820BB6AC |
| Which vehicles are tanks: those whose template has a `_TankPhysics` record. The ZBD2000, M113 (VZ), AMX30, Scorpion90 and M1A2 do, the M151 Softtop (VZ) has a car's. No template has two of the four kinds | Recovered data, the disc's template database |

**Inferred:** that the vehicle, and not the person in it, is always the
target for a player who drives. The mind may keep a record of both; which one
wins was not traced, nor watched in the original.

## Ours

- **Before:** `grenade_gate` (`crates/m2-engine/src/ai_mover.rs`) did not ask
  what the target is.
- **Now:** it does (`TargetKind::takes_grenades`). The kind of a vehicle is
  `VehicleSpec::target_kind`: by its physics record, so the ZBD2000 is a tank
  although the port drives it on wheels. It is set for her
  (`People::her_kind`), for other armies' vehicles (`VehicleSubject::kind`)
  and for what the scripts send a soldier at (`orders.rs`).
- A soldier sent at an object that is neither a person nor a vehicle throws
  none either (the same rule). One sent at a bare place throws as before
  (**invented**: what the original's record of a place would be was not
  traced).

## Still different

- **The aim at a person is not lowered.** The original takes 1.5 m off the
  height of its record of a person. Ours lowers it for nobody: 1.2 m over
  her feet, or over her vehicle's origin when she drives; another army's
  soldier at his chest, its vehicle 1 m over the origin (`soldier_lob`,
  `combat.rs`). Not changed:
  the height the 1.5 m is taken from is not settled. A person's record sits at
  a stance height of 1.6 m (0x822F3F70), to which the middle of their physics
  box is added when they have one; what that is for a person was not traced.
  If it is nothing, the original aims about 0.1 m over the feet, so about 1.1 m
  lower than ours.
- **On main a closed hull hides her from soldiers**, so they have no shot at
  her in many tanks and throw nothing there for that reason alone. Draft PR
  1985 lets them see her; the rule here then decides.
- **Her at a mounted gun that is no vehicle** counts as a person, as before.
  Which of her and the gun the original's soldier goes for was not traced.

## Checks

- `tank_grenade_check.rs`: six tests through the game's own step, on foot, in
  a car, a tank, a wheeled vehicle with a tank's physics, a helicopter and a
  boat. Before the change the last four failed.
- `grenades_go_at_people_and_cars_only` (`ai_mover.rs`),
  `a_soldier_throws_at_another_armys_car_and_at_no_tank` (`npc.rs`),
  `one_sent_at_a_vehicle_knows_its_kind` (`orders.rs`).
- `--tank-grenade-check`: the same with the game's own vehicles.
- Not compared with a run of the original, and not played.
- Play check: drive a tank near hostile soldiers for a minute, no grenades;
  then stand on foot 10 to 40 m from them, and they still throw.
