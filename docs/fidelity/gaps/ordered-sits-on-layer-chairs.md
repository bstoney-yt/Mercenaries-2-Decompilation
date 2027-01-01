# People ordered onto a chair of a mission's layer (functional bug, P2)

Playtest item 29: the UP soldier of The Devastator (OilCon021) stood by his
chair. Changed 2026-12-31 from the contract's script, the 360 program's
decompiled text and the port's code. A first version (PR 1963) was played with
`--up-seat-check` and failed: his order ended at once (see "Why he still did not
sit"). The next (PR 1977) was played with the same check: he sat and got up, but
did not turn to the player. Why, and the fix, are in
[proximity-passes-a-list.md](proximity-passes-a-list.md); with that fix it has
**not been played**. Nothing was compared with a running original.

## Original

| What | Source | Level |
|---|---|---|
| She comes within 60 m of him (`MailTalk`): 2 s later he is ordered to `Enter` the object `UPseat`, at `hiPri` | vz_6de0c204, lines 104-112 and 196-245 | Recovered data |
| That done, he is given an `Idle` goal; she comes within 4 m: `Exit` with `Force`; when that ends, `Face` toward her, given again every 4 s | the same, lines 248-337 | Recovered data |
| `UPseat` (0x122564) is a chair of layer `vz_state_oilcon021`, about 1.5 m from him; its template 0x900001EB has `SocialUse`, `SeatLink` and `EntranceLink` | the study of the playtest's items 25 to 55, from the 360 archive; not read again here | Recovered data |
| `Enter` becomes `HumanUse`: he walks to the seat's entrance and gets on, whatever the seat belongs to | 0x822B1F50, 0x822B22E0 | Recovered code |
| A use's own time is a meter. It rises for anyone on a thing with a `SocialUse` record, but the one task found that ends a use by it is the one for driving about, `CarDriveRoads` | 0x822BDF30, 0x822ABD60 | Recovered code |
| The idle tasks of one in a seat, `CarIdle` and `CarPassengerIdle`, neither look at the meter nor end | 0x822AC7F0, 0x822AC618 | Recovered code |
| So, with his `Idle` goal, he sits until told otherwise | the two rows above and the task table of [ai-planner.md](../ai-planner.md) | Inferred |
| OilCon003's man (`OilCon003_deliv`) has the role `Idle` and is ordered onto `_global_bencha 0x000a0b11`, by its name one of the island's own benches. Nothing follows until she is within 5 m, when he is given `Exit` | vz_6714053c, lines 71-146 | Recovered data |
| He too sits until then | the script would have no use for `Exit` otherwise; what his mind plans for the role was not read | Inferred |
| `Exit` becomes `HumanExit`: it asks for the way out of whatever seat he is in, is done once he is in none, and fails after 5.0 s | 0x822B2C80, 0x822B2CF8, 0x820BAF84 | Recovered code |
| `Exit` on foot fails | no plan has a step for it | Inferred |
| An AI works on the front one of its goals; a new one goes behind it, and `Force` first empties the queue. The port does the same (`m2_game::goal_queue`) | 0x822CEF18, 0x822CEE48, [lua-goals](../lua-goals-event-queues-and-object-filters.md) | Recovered code |
| OilCon003's `Exit` has no `Force`: given while he still walks to the bench, it waits until he is seated, and then gets him up | vz_6714053c, lines 136-146, and the row above | Inferred |
| So an `Exit` with `Force` to one still walking to the seat ends the walk | the row above; what becomes of the running task was not read | Inferred |
| `Face` and `Speak` fail for one seated | [lua-goals](../lua-goals-event-queues-and-object-filters.md) | as given there |

## Port before

- An ordered seat was looked for among the island's own objects only. A
  layer's are kept apart (`WorldIndex::state_objects`), so the order waited
  for a vehicle of that name for ever and its callback never came.
- `Exit` failed at once for anyone not in a vehicle.
- A sit ordered on one of the island's own benches ended after the bench's
  time.

## Why he still did not sit (PR 1963)

His order failed in the step after it was given. The log did not say why; it
follows from the log, the code and the archive:

- The chair's seat takes three clips: sitting `4606d921`, getting on
  `af07fe8d`, getting off `5c48fd01` (recovered data: the template's
  `SeatLink` and `VehicleAnimationSet` looked up in the stance and action
  table and the vehicle animation table of the 360 archive).
- A person whose body has other bones than the people's rig got only their
  gaits, idles, aim and fight clips (`Rig::for_skeleton`). The log has his body,
  `0d0b8cf5`, with 80 bones and 47 clips; the people's rig has 92 bones and
  3903 clips.
- None of the three is among those 47: they are picked by the on-foot table and
  by a list in the code, and neither names the chair's.
- So `Social::job` had no clip for him to sit by, and the order failed. It would
  have failed on every ride: neither the machine's load nor the rule that the
  chair must stand decides it. (Whether that rule was met on that ride the log
  does not say.)

The orders' tests did not show it: their man was on a rig with every clip.

The rest of his way was read in the archive too: the chair stands 1.46 m from
him, its model has the seat's node (`d5b2c61f`), and its entrance is that same
node, with a `UseDistance` of 1.0 m.

## Port now

- `orders.rs` finds the seat among both, and `Exit` gets a person off such a
  seat by the seat's own clip.
- A kind of person's rig keeps the clips of every usable thing with seats
  (`social::clips`). **This reaches the benches and chairs that call people over
  too**: anyone whose body has other bones than the people's rig could not sit
  there, and now can. That things call people over is recovered code
  (0x822F96B8, 0x82400440; `m2_engine::social_use`).
- An order that fails says why in the log, and so does a thing with no seat for
  the one it calls. So does one put out of a seat they were ordered to: hit,
  alarmed, held, fleeing, knocked down, or the chair gone. (Not one killed or
  taken out of play in the seat.)
- `Exit` with `Force` to one still on their way to a seat ends the walk, and
  fails. Before, they went on and sat down. Without `Force` it waits, as above.
- A sit the scripts ordered has no end of its own. One a bench called over
  itself ends as before.
- `Face` and `Speak` fail for one sitting by order, as in a vehicle. They
  would wait for ever otherwise.

Six scripts give an `Enter` goal. Two are for things to sit at: OilCon021's
chair and OilCon003's bench. **OilCon003's man changes too**: he no longer
gets up after the bench's time, and his `Exit`, which failed, now gets him up
as she comes within 5 m. The other four are for vehicles, by their names and
context (OilCon020's `stager` was not looked up). Vehicle boarding was not
touched.

## The port's own (invented)

- A layer's chair that is wrecked, knocked away or taken down with its layer
  seats nobody, and whoever sits on it is put on their feet at its entrance.
  What the original does with a rider whose chair is struck was not read.
- Someone sitting by order and then sent along a way still leaves only when
  the thing's own time is up, as before. The original's planner would put
  `HumanExit` first (inferred from the task table). No script found does this.
- As for the island's benches: he gets up if alarmed, held or hit.
- `Exit` ends the walk of one a bench called over by itself too. Five scripts give
  an `Exit`; whether any meets such a person was not looked at.

## Open

- Usable things of the layers still call nobody over by themselves
  (`social.rs`), where the 360 runs a timer for every loaded one
  (0x822F96B8, 0x82400440).
- The seat's place is the one the layer gives the chair, not where a chair
  with a body of its own may have been pushed.
- The time from the order to his sitting and from 4 m to his standing was not
  measured in the original.

## Play check

Start The Devastator and walk up to the UP soldier: he should sit on the
chair as you come near, stay there while you wait 40 s about 10 m off, get up
at about 4 m, turn to you, and the Talk prompt should work. In OilCon003 the
man on the bench should stay seated until you are about 5 m off, then get up.
