# Vehicle gunners aimed without the wandering miss

Changed 2026-12-29; not yet played.

Class: Known deviation. Mapped note it was compared with:
[soldier-fire-control.md](../soldier-fire-control.md).

An AI gunner in a vehicle aimed every round at the exact point. Only his
gun's own cone spread them. Soldiers on foot had the 360's wandering aim
(`AimWander`), gunners had not.

## Whom the wander covers

| Port before | The 360 | Level | Now |
|---|---|---|---|
| Crews of the armies' vehicles, pursuers' gunners: none | `FireCtl_Think` 0x822C95D8 runs for cars (0x822ACB28), boats (0x822A9750), tanks (0x822B6508) and turrets (0x822B7C10) as for soldiers (0x822B3130), and calls `FireCtl_UpdateAim` 0x822CB030, which asks neither who shoots nor from what | Recovered code | They wander (`crews_fire`, `pilots_fire`), wherever the port has them fire: not a tank's main gun, next row |
| A tank's main gun (and any gun the port counts as a cannon): no AI driver fires it, `Combat::fire_mount` refuses his seat | The tank's task 0x822B6508 runs the same fire control, so its aim wanders | Recovered code | **Still open**: no shot to wander. The guns of the tank's other seats fire, and wander |
| Allies on her vehicle's guns: none | The same task, `TurretAttack` 0x822B7C10 | Recovered code | They wander (`gunners_fire`) |
| Helicopter pilots: none | 0x822AE598 wanders the point itself, gives that to a turret, then has 0x822CB030 wander it again: twice a think while he holds the trigger | Recovered code | Twice a frame while the trigger is held, once otherwise |
| Emplaced guns: the AI gunner does not fire at all ([emplaced-gun-crews.md](emplaced-gun-crews.md)) | He runs the turret task, so he wanders | Recovered code | **Still open**: no shot to wander. `mounted_aim` is there for when he fires |

Her own aim, soldiers on foot, damage and rates of fire are as before.

## Where each value comes from

| Value | Source | Level |
|---|---|---|
| `Accuracy`, `Honorable` | The rider's own `Ai` record, copied into his mind at 0x822D7D50 (mind +0x1720, +0x1728). Not the vehicle's | Recovered code |
| Their numbers | 360 template database: VZ 0.40 / 0.80, guerrillas and oil 0.50 / 0.80, pirates 0.35 / 0.80, Chinese 0.80 / 0.75, Allied 0.90 / 0.80. Read from the game's data at run time, not written into the code | Recovered data |
| How far she faces away | Her camera's heading against the line to her (0x822BFAC0); 0 for a vehicle, and for a target that is no player | Recovered code |
| The miss, the goal, the spring, the share by distance (d − 2)/38 | 0x822BFD90, 0x822BFCA8, 0x822BFFC0, as for soldiers | Recovered code |
| How far a round may leave the barrel | The gun's `MaxAimAngleAi`: the shot loop 0x82283A10 turns the round back to it; 0 means along the barrel (0x823F8D90) | Recovered code |
| Its numbers | All 178 weapons mounted on something in the 360 database have one above 0: 15 degrees for 166, else 5 to 45. So the wander shows with every one | Recovered data |

The gun itself is laid on the point before the wander (0x822C95D8 sends that
one to the turret). Only the round goes to the wandered point.

What the rule gives a VZ gunner (0.40 / 0.80) from 40 m or more, before the
random part: some 0.2 to 0.5 m off when she faces him, some 4 to 13 m with
her back to him. Worked out from the rule, not measured.

## Inferred

- The barrel is taken as laid exactly on the point. While a turret is still
  turning, the 360 holds the round to the angle from where the barrel is.
  The same goes for a gun with no turret (a helicopter's rocket pods, a nose
  gun): the 360 holds its round to the angle round the nose it is fixed to,
  the port to the angle round the line to the target. With the target well
  off the nose, a wide miss can so leave further from the nose here.
- The aim starts at the vehicle's middle, as the port's lead does, not at
  the gunner's.
- With her in a vehicle, that vehicle is the target and her back counts
  nothing.
- Which of her allies has which gun is not kept: their values go to the
  seats by entity order.

Invented: a rider whose template is not known has a plain VZ soldier's
0.40 / 0.80. The 360's registered defaults are 0.50 / 0.80 (0x823ED6A0).

## Open

- In a think that picks no new goal, `Mind_MoverTick` 0x822BE240 slows the
  offset's speed by 0.95. `AimWander` does not, for soldiers or gunners.
- Soldiers here count a target other than her as side on, and her by the way
  her body faces. The 360 counts 0 and her camera. Left as it was: this
  change was to leave soldiers alone.
- An object near the target can draw the aim (0x822BFD90), and co-op has
  values of its own (mind +0x1724, +0x172C). Neither is ported.
- The 360 was not run, so no hit rate was measured on it.

## Game check

`--gunner-wander-check` puts the game's grenade-launcher HMMWV, a Venezuelan
soldier at its gun, before her and measures how far apart a minute of its
rounds go, facing it and with her back to it, the gun's own cone taken off.
It passes when they spread at all, and more than twice as far at her back.
That bar is the check's own, not a measurement of the 360. It uses the values
of a plain VZ soldier, which are also the stand-in's, so it does not show
that the data's are read; `play_gives_the_gunners_their_templates_accuracy`
does. Not yet run with the game's data.

## Play check

1. Stand still in the open 40 to 60 m from an enemy gun truck, facing it,
   for a minute. Then the same with your back to it. It misses a little in
   the first and far more in the second. Before, both were the same.
2. The same with an attack helicopter.
3. On foot against a rifleman, and with your own gun: as before.

Tests: `a_vehicle_gunners_aim_wanders_by_his_own_accuracy`,
`a_vehicle_gunner_misses_her_back_wider_within_his_guns_angle`,
`a_pilots_aim_wanders_twice_a_think_as_he_fires`,
`her_back_counts_only_on_foot`, `those_at_her_guns_aim_as_they_did_on_foot`,
`a_mounted_guns_wander_is_held_to_its_ai_angle`,
`a_fighters_aim_is_found_by_his_templates_name`,
`play_gives_the_gunners_their_templates_accuracy`,
`a_crewed_trucks_rounds_go_wide_and_wider_at_her_back`.
