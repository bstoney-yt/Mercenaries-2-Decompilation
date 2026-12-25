# Spawners starved: no vehicles or soldiers at the UP HQ, few enemies

Seen 2026-12-24 (play tests on main 0bd215b6 and later): no vehicles and
hardly a UP soldier at the UP HQ, few enemies at outposts and in
Maracaibo, and a red X on the UP HQ's blip. Found by reading the logs
against the mapped code ([spawners.md](../spawners.md),
[population-density.md](../population-density.md)). Changed 2026-12-25; not
yet played.

Class: Known deviation. Priority: P1.

## Where the port differed

| Port before | The 360 | Level | Now |
|---|---|---|---|
| At most 8 standing and 8 driving spawner vehicles in the world. None was ever taken away, so 8 gun trucks up to 800 m off held all the standing places. The log shows 8 roadblock trucks put out, then `no room` for every spawner by the HQ | No limit on vehicles found. Live spawners are limited: 256, in lists of 100, 200, 200 and 64, 33 of `SpawnerType` 6 (0x82241D60, 0x82244E58, 0x82244B18, 0x82245188, 0x82244FF0, 0x82244D40) | Recovered code | The pool, shared by people and vehicles |
| A vehicle spawner with no `ActiveRadius` reached as far as field 56 (1500 m on path spawners) | Live while its owner is awake, 1.2 x `Distance`; field 56 is the leash (0x82243BB0, 0x82243320) | Recovered code | As the 360 |
| Vehicle spawners skipped the start test (off in the data or by script, `ChanceNotActive`) | Every start runs it (0x82241C38) | Recovered code | As the 360 |
| A path group made one person | It makes `PathCount` people at once, spread over the path, then is used up (0x822413A0) | Recovered code | As the 360, at most 8 |
| A spawner that sends once (`SpawnerType` 2 or 5, or a `ChanceToDeactivate` roll) was freed at its next look, 0.1 to 3.1 s on, though its person's model was still loading or she was not yet near enough. That person never came | The person is made at that look (0x82243CA0), so the spawner has its occupant | Recovered code | It keeps the one it sent |
| Spawners of layers not in took pool places, and could be used up before the layer came in | An object not streamed in has no live spawners (0x82243BB0) | Recovered code | Only layers that are in |
| One used up and freed stayed so for the session, and its chance was rolled once | Each start is from the record, with a new roll (0x822457B8, 0x82241C38) | Recovered code | As the 360 |

Keeping the one it sent has a limit: a building's or seat's spawner is
freed as soon as its owner is destroyed (the first test of 0x82240918 and
0x822418A8, Recovered code), and one sent but not yet in does not come. All
of a path group are picked by the record's pick mode from the one deck, as
its first is (Inferred: the 360 makes every one through 0x82243CA0, which
picks). One of them who can't be drawn is left out.

The first row is what kept the vehicles in: shown by the log. How much each
of the people's rows cost at the HQ and the outposts is not known: no log
said what was asked for. The next one will.

## Invented, kept or new

- Spawners start nearest first. The 360 takes them as their owners wake.
- At most 8 spawner vehicles are read from disc at once, nearest first.
- A spawner's vehicle left alone is taken away past 250 m once its
  spawner's owner sleeps. The 360 takes those that joined traffic at 160 m
  (0x82263318 kind 1); what becomes of the rest is not traced.
- One vehicle out for each spawner, whatever its type.
- Vehicle spawners run while she plays, on foot or in a vehicle, and stop
  while the port's free camera flies (`Game::on_foot`, which means just
  that).

Inferred: a `SpawnerType` 6 spawner counts in the free-standing list too.

## What did not cause it

- #1706 (endless pickups): the caps of 8 date from 2026-10-06 (360c11f1)
  and #1706 left them alone. It kept the player's own vehicle out of the
  count, as before.
- The death and gate changes (54df02bb, 5b7aadd2, 000d5885, e2537a62) touch
  neither the spawners nor the population code.

## The red X

The game's own scripts put it there. The X was noted at 21:17 on
2026-12-24, in the hijack session, whose log ends at 21:30. In that log, as
contract OilCon002 begins, the scripts change the marker on
`Starter_Oil0_Entrance` from `HUD_HQ_OC` to `HUD_HQ_OC_locked`, and the save
lines after it list the contract as active. That it still was at the moment
of the note is Inferred: the log's lines carry no clock. The evening
session's log keeps `HUD_HQ_OC` throughout and is no evidence for the X.
So it marks an HQ closed during a contract, not hostility,
and the port draws what it is told. From samples; that the `_locked`
picture is the one with the red X is Inferred from its name.

## Open

- The scripts turning a spawner group on again after it was used up: the
  360 starts it afresh (`Spawner_StartGroup` 0x82242DC8, Inferred); the
  port waits for its owner to sleep and wake.
- The box that must be clear before a free-standing spawn (0x82153B30).
- A place's soldiers standing without fighting (8 at one outpost, 0
  fighting): not looked into here.

## Play check

Visit the UP HQ, two outposts and the city, on foot and in a vehicle, and
stay a minute at each. Say who and what stands there, and the frame rate:
more vehicles can now stand near her than before. Send the log: the
`spawner people`, `spawner vehicle` and `spawners` lines.

Tests: `far_vehicles_do_not_keep_the_near_ones_in`,
`what_is_left_far_behind_goes_and_comes_again`,
`the_pool_and_the_start_test_hold_vehicles_as_they_do_people`,
`a_once_spawner_sends_its_one_though_their_model_loads_late`,
`a_once_spawner_s_one_waits_for_her_to_come_nearer`,
`a_layer_not_in_has_no_live_spawners`,
`a_path_group_makes_all_its_people_along_its_path`,
`nobody_comes_out_on_a_destroyed_owner`,
`a_path_group_s_people_are_all_picked_by_its_mode`,
`a_path_group_goes_on_without_one_who_can_t_be_drawn`.
