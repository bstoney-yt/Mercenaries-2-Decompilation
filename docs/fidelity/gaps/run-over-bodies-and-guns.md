# People run over, shot in a jeep's seats, and their guns

From the play test of December 2026: soldiers run over passed through the
jeep and the player, soldiers shot out of a jeep vanished, and none of a
jeep's crew dropped a gun. Class: Functional bug. Priority: P1. Read from the
360 program and its data. **Not yet played**, and no Xenia run was made.

## What was wrong

- **Run over.** A vehicle stopped a person's walk, but nothing moved a person
  who stood still when the vehicle came at them. Under 6 m/s of closing no
  harm is done either, so the hull went over them and they stood inside it.
- **Shot in the seat.** The rider was taken off the vehicle's list, and
  nothing else happened.
- **Guns.** Only those killed on foot dropped anything, and only when the
  layers' own spawn named their template. Those put out of a vehicle, made by
  the scripts or picked from a spawner's list had none.

## Original and port now

| Behaviour | Original | Source | Port |
|---|---|---|---|
| A vehicle meets a person | a person's proxy is on layer 21, which meets a vehicle's 8, 9 and 11, at any speed | recovered code, the filter set up in 0x82164A58; contacts in 0x82176830 | they are taken along by the hull's shapes |
| One inside a hull | put out at 1 m/s | recovered code, 0x82176F38 | the same |
| When it hurts | from 6 m/s of closing, the vehicle at 1 m/s or more | recovered code, 0x8228B5F0 | unchanged |
| Knocked down or staggered | knockdown from 2 damage, limp at once | recovered code, 0x824203F0, 0x82422480 | unchanged |
| Killed in a seat | by the seat's `SeatDieAction` | recovered code, 0x82289F40, 0x82287EC0 | the same, below |
| Gun dropped | on entering `Die`, `DieAnimatedRagdoll` or `Dead`, in any stance, whoever is no player drops the primary weapon | recovered code, 0x82280FF8, 0x8228F170 | the same, seated or on foot, whether or not they fight the player. Before, only those fighting her did |
| Which gun | the `EquipmentLink` marked in use whose `Equipment` type is 0 | recovered code, 0x8228EB50 | the same. A soldier with an RPG no longer drops his pistol too |
| Pickup by the `Soldier` script | none for one killed in a seat, else every third death | the game's script 75e8c74d | the same; those in seats now count as deaths |
| Whose death that script counts | those whose template's `ObjectScript` is that script: 204 templates, every faction's soldiers and officers among them. `Civilian` and `Civ Casual (male)` have none, nor do `OC Executive` and the like | 360 data, `ObjectScript` | the same, on foot, in a seat and out of a wreck. Before, whoever fought her counted on foot, and nobody else. Port's rule: one of no known template still goes by that |
| What `SpawnOnDeath` names | spawned for whoever dies, before the stance is looked at, so also for one killed in a seat | recovered code, 0x82289F40 | the same for those in seats now, whether or not a body stays; on foot, also for those who don't fight the player |
| Crew of a destroyed vehicle | every rider, whatever the seat, is taken out, set at their exit and then killed | recovered code, 0x822A5D98, 0x822A1280 | the same: a body and a gun at each exit |
| A limp body and a vehicle | the ragdoll's layer, 20, meets a vehicle's 8, 9 and 11 | recovered code, the filter's row 0x28C5BB6F, the layer set in 0x8218F980 | the same: it is pressed out of the hull and lies on it or beside it |
| How long a body stays | the dead are listed (64 at most) and trimmed to a limit, the farthest unseen first | recovered code, 0x822089B0, 0x8220A578, 0x8220A3F8 | unchanged. The limit's value (0x83133ED8) was not found, and the port's 32 is Invented |

### `SeatDieAction`

| Value | Seats (360 data) | What happens |
|---|---|---|
| 0, the default | 378, among them the driver's and passenger's of the VZ `M151` jeeps | `InVehicle` `Die` plays in the seat, then the person is **removed from the world** (0x822A5820) |
| 1 | 9, among them the gunner's of the VZ `M151` jeeps | `InVehicle` `DieAnimatedRagdoll` plays, then a limp body leaves the seat where it is |
| 2 | 6, the emplaced guns' | out of the seat at once, limp |

So in the original a jeep's **driver and passenger do disappear** once their
death clip is over. Only the gunner's body stays. This also gives a source to
[emplaced-gun-crews.md](emplaced-gun-crews.md)'s gunner, who falls limp at
once.

An emplaced gun's gunner drops his gun by the same rule.

## Inferred or invented

- **Inferred:** a hull takes a person along at its own speed. The library's
  solver for the proxy was not read.
- **Inferred:** a person taken along counts as moving with the vehicle in the
  next contact, so a push that speeds up does not become a hit.
- **Inferred:** the limp body leaves the seat at the vehicle's speed. A
  vehicle wrecked during the clip ends it early.
- **Inferred:** a person standing on a hull, or right under one, is left alone.
  The limit for "right under" is Invented.
- **Port's rule:** a boat pushes nobody. Its crew and passengers stand among its
  own shapes. The original's boats do have layers that a person meets.
- **Inferred:** a destroyed vehicle's crew, once out, die and leave things as
  anyone on foot does. That includes the `Soldier` script's every third pickup,
  since they are no longer in a seat.
- **Invented:** that crew's bodies appear only within 200 m of the player, as
  far as people are drawn.
- **Inferred:** every crewman has his primary in his hands when he is made in
  a seat.
- **Invented:** a crewman's gun is laid on the ground 0.4 m beside the hull, on
  his side. The original gives it a body thrown up at 2 m/s (0x820C77A4) and
  lets it land. The port's pickups have no body. An emplaced gun's gunner's is
  laid 0.4 m behind him for the same reason.
- **Port's rule:** the seat counts as empty from the killing shot on. The
  original's rider holds it until he is out of it.

## Still different or unknown

- **Unknown:** whether the original keeps a rider's limp body from meeting the
  vehicle he fell in. No such exception was seen in the code that builds and
  starts the ragdoll (0x82427828, 0x82191118, 0x8218F980), but its collision
  group was not traced. The port has no exception.
- An emplaced gun destroyed with its gunner on it still takes him with it,
  without a body or a gun.
- The player is not taken along by a vehicle. The proxy is the same in the
  original.
- What a dropped gun's rounds come to was not fully read.

## Verification

Tests, synthetic data only: `physics.rs`
`a_car_takes_someone_along_and_never_goes_through_them`,
`someone_inside_a_parked_car_is_put_out_of_it`, `a_boat_pushes_nobody`,
`a_body_gone_limp_in_a_seat_comes_out_of_the_hull`; `npc.rs`
`a_slow_vehicle_pushes_people_and_does_not_pass_through_them`,
`one_taken_along_is_not_hit_by_the_car_that_takes_him`,
`a_soldier_the_scripts_made_dies_as_his_template`,
`spawners_send_out_whom_their_list_names`; `seats.rs`
`a_seat_says_what_becomes_of_its_dead_rider`; `tuning.rs`
`the_gun_in_hand_is_the_weapon_in_use`; `hijack.rs`
`a_jeeps_crew_shot_in_their_seats_drop_their_guns_and_the_gunner_his_body`,
`a_seated_death_lasts_as_long_as_its_clip`,
`a_destroyed_jeeps_crew_die_outside_it_and_drop_their_guns`,
`a_destroyed_cars_civilians_are_no_soldiers_deaths`,
`one_killed_in_a_seat_leaves_his_templates_pickup_too`,
`an_emplaced_guns_gunner_drops_his_gun_as_he_falls`; `game.rs`
`one_put_out_of_a_vehicle_drops_his_gun_and_only_that`,
`a_soldier_who_does_not_fight_her_leaves_his_things_too`.
`--slow-push-check` drives her vehicle into a standing soldier at 2 and 4 m/s
and wants him moved on, not only reached; `main.rs`
`the_slow_push_check_wants_him_moved` runs it in a world made by hand.

Play check: drive a jeep into soldiers on foot, slowly and fast. Slowly, they
should be pushed along; fast, knocked down or killed, and never inside the
jeep. Then shoot a jeep's gunner and driver. The gunner's body should fall and
stay, the driver should slump and then go, and a rifle should lie beside the
jeep for each. Blow up a jeep with its crew aboard: a body and a rifle should
lie beside it for each of them. The log's `rider:` and `drop:` lines say what was done.
