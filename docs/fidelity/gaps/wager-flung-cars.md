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
either side. In our test, on the ground below, all four come down 45 to 75 m
in front of the guns.

## The ground they are made on

Read in the 360's terrain cells (recovered data). The drawn mesh at its finest
and the collision mesh agree within 0.15 m at every point below.

| Template | Made at height | Ground there | Origin above the ground |
|---|---|---|---|
| `L300 (Fling Forward)` | -14.32 | -14.04 | -0.28 m |
| `R90 (Fling Right)` | -14.03 | -14.03 | 0.0 m |
| `R90 (Fling Left)` | -14.32 | -14.0 | -0.3 m |
| `L300 (Fling Backward)` | -21.57 | -23.9 | 2.3 m |

- The fourth is made past the lawn's edge, where the ground falls away. The
  lawn (-14.0) reaches to about z -745; under that car's way it is at -17.1 at
  z -730 and -20.7 at z -720. The car is 7 to 9 m over it at those points.
  The layer's marker at its start (-16.2) stands in the air, 7.7 m up.
- The first and third stand 0.3 m into the lawn: their wheels, and about
  0.2 m of the L300's body (the lowest point of its collision meshes is 0.12 m
  over its origin; the R90's was not read).
- **Original (recovered code):** the height given is the height used.
  `Pg.Spawn` (0x82336B70, 0x82336490, 0x82409B38) and a car's activation
  (0x823FDB60, 0x821831B0) are not among the callers of the ground query
  (0x82194E20), and no other correction was seen in them.
- **So** ours lifts none either. The two in the lawn are pushed up by their
  wheels' springs, whose push is the original's, with no cap (0x8219F510, at
  0x8219F6CC to 0x8219F754). With their templates' springs that is 0.6 to 1.1 m
  after 1 s in our test. Not measured in the original.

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
- **Unknown:** what the original's physics does with the bit of body in the
  lawn. In ours it adds nothing to the throw.
- **Not handled:** a car made whole under the ground falls for good here. What
  the original does with one was not traced: none of these four is.
- **Not compared:** how the cars land, what the landing does to them, and how
  long the first takes to come up after she reaches the guns.

## Verification

- `the_wagers_cars_fly_from_where_its_script_makes_them` (`m2-alpha`
  `mission.rs`): the four cars at the script's own heights, over the ground
  above (level across x, its slope along the fourth car's way): places and
  velocities at the start and after 1 s, and where they come down.
- The two tests in `m2-engine` `initial_velocity.rs`.
- `--fling-check`: the same four templates made round her in the game, with its
  data. **No verdict yet:** played on 2026-12-29 for PR 1923, both commits
  ended at 10.0 s of play, the length of a run without `--mission-seconds`.
  It is now run with `--skip-to PmcCon001 --mission-seconds 125`: the check
  itself gives up at 120 s (`FLING_WAIT`), and it makes the cars once she
  stands on the contract, where the skip moves her.
  `a_fling_check_waits_for_the_contract_and_ends_within_its_play` holds both.
