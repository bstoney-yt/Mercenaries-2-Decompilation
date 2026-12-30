# The weapons wager's cars stood still instead of flying

Functional bug, played by Brendan in PmcCon031 on main 81ad223c: in the
recoilless rifle part the target cars stood right in front of or behind the
guns, where they cannot aim.

## Compared with the original

Read in the 360's scripts, code and data. Nothing here was measured in a run
of the original.

- **Original (recovered data, script 3330ba97, `_SpawnCar`):** ten cars, one
  at a time, each picked at random from four. The script makes the car at a
  fixed place with no yaw and does nothing else to it: no impulse, no speed.
  The next one comes 10 s later, or at once when one is destroyed.
- **Original (recovered data, the template database):** each of the four
  templates has an `InitialVelocity` record. Six templates in all have one.
- **Original (recovered code, 0x82186C58, from 0x821831B0, which a car's
  activation 0x823FDB60 calls):** as an object's physics first gets its
  bodies, the record of the object, else of its template (0x823DAF68), is
  added to the body's velocity and spin. Its local vectors are turned by the
  object first. The record's four fields are named by 0x823EA300.
- **Ours, before:** the component was never read, so each car stood where it
  was made. The first of the table stood 14 m behind the guns.
- **Ours, now:** read by `m2_engine::initial_velocity`, given by `send_off`
  (`m2-alpha` `mission.rs`) as a vehicle the scripts made comes into the
  world.

The guns stand at x 2759 and 2764, z -854 and -852, looking along +z
(recovered data, layer `vz_state_pmccon031`).

| Template | Made at (x, z), from the guns | Velocity, m/s (x, y, z) | Spin, rad/s |
|---|---|---|---|
| `L300 (Fling Forward)` | 2760, -868: 14 m behind | 0, 20, 17 | 15 |
| `R90 (Fling Right)` | 2822, -839: 62 m to the side | -15, 15, 10 | -15 |
| `R90 (Fling Left)` | 2689, -810: 85 m to the other side | 15, 20, 0 | 15 |
| `L300 (Fling Backward)` | 2774, -710: 144 m ahead | -5, 18, -20 | -15 |

So only the last one comes towards the player from the distance. The first
goes up from behind and over the guns, and the other two cross in front from
either side. On flat ground all four come down 45 to 65 m in front of the
guns, 3 to 4 s after they start.

## Red barrels

- **Original (recovered data):** the wager's layer has three
  `_global_explosivebarrel_Long_Hibernation`, at (2866, -910), (2892, -868)
  and (2907, -911): all among the grenade launcher part's columns. All 751
  layers were searched for the three templates with the barrel's model: the
  others within 300 m are in layers the script does not load, of other
  contracts and of a fuel depot 220 m away. The script loads
  only `Vz_State_PmcCon031` and `Vz_state_PMC`, and makes no barrel.
- **So** the machine gun and recoilless rifle parts have none, as in our game.
  Nothing was changed.

## Inferred, and not done

- **Inferred:** a car's spin is held to 3π rad/s, the cap the body builder
  puts on the bodies it makes (0x8216A400). A car's setup is not seen to
  change it.
- **Inferred:** a vehicle the scripts move is not sent off again. On the 360
  the move keeps the body (0x82181D78); here it is made anew.
- **Not done:** a flung car that sleeps and wakes gets new bodies on the 360,
  and would be sent off again. Here it keeps its body.
- **Not done:** one of the other two templates with a record is a prop with a
  slight spin (0.05 rad/s about x and z), the other is all zero. Props are not
  sent off here.
- **Unknown:** the height of the ground where the fourth car is made. The script
  gives -21.6; the marker the layer has at that spot is at -16.2.
- **Not compared:** how the cars land, what the landing does to them, and how
  long the first takes to come up after she reaches the guns.

## Verification

- `the_wagers_cars_fly_from_where_its_script_makes_them` (`m2-alpha`
  `mission.rs`): the four cars' places and velocities at the start and after
  1 s, and where they come down.
- The two tests in `m2-engine` `initial_velocity.rs`.
- `--fling-check`: the same four templates made round her in the game, with its
  data.
