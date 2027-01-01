# Two of the hero's lines said without their condition

Behavioural discrepancy · P2 · **both causes corrected; not heard in play.**
From the playtest of 2026-12-29: item 44 (Chris says the "payday" line every
time a car blows up, whoever blew it up) and item 46 (Chris says his "Police!"
joke on getting back on an empty bike). Evidence levels are those of
[the fidelity README](../README.md). More on the chatter:
[chatter-manager.md](../chatter-manager.md).

## 44: the line at every wreck (cue `edea2685`)

**The original.**

- From samples (all 22 chatter tables of the 360's `vz.wad`; Chris's is
  `9c417637`): the cue stands in one set only, for the event `Destroy`
  (0x8AE3D3BD) about a person of the oil company (`OC`), done by the speaker
  himself. It is one of five equal lines there and waits 100 s after it is
  said.
- From samples: neither Chris's nor Jennifer's table has a set for a destroyed
  vehicle. Mattias's has one, cue `1da2d5ed`, for a hostile `APC`.
- From the 360 code: a killing hit posts `Destroy` for the victim, for whoever
  dealt it, and for one person within 20 m of them (0x82289650, 0x822882C0,
  0x822881C8). The sets that fit are found by 0x821AC6F8, the target's words by
  0x82254450; `Hostile` is a relation below 0 (0x822F0A70).

So in the original Chris has nothing of his own to say when a car blows up.

**Ours, before.** Every wreck, whoever caused it, was a remark of the hero's
own (`Combat::wreck`). No event was mapped for it, so a stand-in was said: this
cue for Chris, `1da2d5ed` for Mattias, `8eeeb3db` for Jennifer (from samples, a
line about running over a civilian). The stand-ins were our invention.

**Ours, now.** `Combat::remark_wreck`: another's wreck is no remark. The hero's
own wreck of a hostile side's vehicle is a `Destroy` with the vehicle's words,
looked up in their table, so only Mattias has a line, for an APC. The three
stand-ins are gone. The cue is still said about oil company soldiers Chris
kills.

From the 360 code: a vehicle with seats is as hostile as the most hostile of
those in its driver or gunner seats (0x822F0AE8, asked by 0x822F0A70), and an
empty one stands at 0, so it is not hostile. Ours takes the side of the first
of its crew that has one, passengers too, which differs for a mixed crew or a
vehicle with passengers only. ([riders.md](../riders.md) calls 0x822F0AE8 the
nearest gunner or cargo. Read again here, it keeps the lowest relation, and
the two flags are `bIsDriverSeat` and `bIsGunnerSeat`.)

Inferred: a relation below 0 either way round counts as hostile.

The crew of a destroyed vehicle die outside it (0x822A5D98, 0x822A1280;
`crew_dies_outside`). Ours asks whose vehicle it was before they are put out,
since afterwards it has no side. Which of the two the 360 does first was not
traced.

## 46: the "Police!" line on an empty bike (cue `df5857be`)

**The original.**

- From samples: the cue is one of the lines of Chris's set for `Hijack`
  (0xAC892801) of any vehicle, done by himself.
- From the 360 code: getting in posts that event for the hijacker in one place
  (0x8229F65C, in 0x8229F440): there is someone in the seat to pull out, no
  action hijack starts (0x822A3098), and the entrance's door is there and shut
  (0x8229DD28). With no door in the way the rider is pulled off at once
  (0x822A3490) and only the rider speaks (0x822F2EC8). After an action hijack,
  too, only the one thrown out speaks (`Vehicle.HijackComplete`, 0x82347AD8).
  **An empty vehicle posts nothing.**

**Ours, before.** Any car or bike the hero got into was a `Hijack`, empty or
not (`Game::car_remark_due`).

**Ours, now.** It is one only when a rider was pulled out through a door
(`ride::taken_through_door`, `Game::robbed`).

Inferred: a vehicle with no seat data, or one taken by a shortcut with no
entrance, counts if a driver was put out. Not ported: a door already open or
torn off, which in the original makes the hijacker silent.

## The log

- `voice: the <vehicle> is wrecked, by the player / not by the player: ...`
  says for each wreck whether a line is due.
- `voice: the player is in a vehicle (<kind>), its rider pulled out through a
  door / nobody pulled out through a door: ...` says it for each boarding.

If either line is heard again, the log entry just before it shows which
condition let it through.

## Tests

`a_wreck_is_hers_only_if_the_hit_was`,
`a_step_remarks_only_on_a_foes_vehicle_she_wrecked`,
`a_wrecked_vehicle_gets_no_line_meant_for_a_person`,
`an_empty_car_earns_no_car_remark`,
`she_speaks_of_a_ride_taken_only_through_a_door_with_someone_behind`,
`the_use_key_earns_her_car_remark_only_through_a_door_with_a_rider` (by the use
key, as in play: in, out and in again, with a door and without). Each was
seen to fail with its change undone.

## Not established

- Whether any motorbike's entrance names a door in the data. If one does, its
  rider pulled off gives the hero a line, in the original and in ours.
- How often the original is heard to say either line: nothing was recorded.

## Seen on the way, not changed

- How often a remark is made at all (a chance of 0.8 or 0.3, and 10 s between
  two) is invented on our side. The original draws a line, and a draw that
  lands on one still waiting gives silence (0x821AC400); ours draws among the
  rest.
- The heroes' sets for kills mostly name the hero, not "self", as the one who
  did it, and Jennifer's ask for `Hostile`. We pass neither for people, so most
  of Mattias's and Jennifer's kill lines are never said.
- The `Hijack` remark carries no words for the vehicle, so the sets for a bike,
  a car or a truck are never used.
- The one person within 20 m who may speak of a kill is not ported.

## Play check

As Chris: blow up empty cars, and let others blow some up: no line. Kill
several oil company soldiers: the line may come, at most once in 100 s. Get off
a bike and back on: no line. Pull the driver out of a car through its closed
door: a line may come.
