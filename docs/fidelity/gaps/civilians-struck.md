# Civilians struck: reaction, screams, chatter and the penalty

Issue 1641, from the play test of 2026-12-17: a struck civilian showed no
reaction, nobody near screamed or panicked, and a kill cost nothing. Builds
on draft PR 1654 and takes over its gap notes. Changed 2026-12-26 from the
mapped notes, that PR's notes and the port's code. No game files, 360
program or Xenia run were at hand, and it is **not yet played**.

Class: Functional bug. Priority: P1.

## What main did before

| | By a shot | By a blast | By a vehicle |
|---|---|---|---|
| Struck, alive | a stagger if the rig has the clip | a stagger for an `Explosion` or `ExplosionLarge` | a knockdown from 2 damage, else a stagger |
| Those near | fled within 20 m of the **shooter** only; the hit's own alert was dropped for 10 s after the shot | fled within 20 m | fled if in the car's way, or by the hit's own alert (3 to 15 m) |
| Killed: 10 m panic | none | none | none |
| Killed: penalty | none | none | none |
| Voice | one stand-in line as someone starts to run | the same | the same |

Why the penalty never came, each enough alone:

1. The casualty test returned when the hit killed (`npc.rs`
   `civilian_casualty`).
2. The scripts were given the number 1 as the killer, not her character's
   handle, so they charged nobody (`mission.rs`).
3. A spawner's person was read as no civilian from the spawner's own object.
4. A casualty without a spawn entity (put out of a car) was dropped.

## Original and port now

| Behaviour | Original | Source | Port |
|---|---|---|---|
| A killing hit runs the casualty meter | the damage handler 0x82289650 runs the meter (0x822D9990, at 0x82289A24) before the health (0x82289CE0) | recovered code, read for PR 1654; not read again | the same |
| Who is charged | the damage's attacker, third argument of `ResolveCivCasualty` | recovered code, 0x822D9990, 0x822F1FB0 ([civilians.md](../civilians.md)) | the hit's own attacker: a soldier's kill of one she grazed is not hers |
| The amount | 5,000, doubled every 20th casualty, to 1,000,000 | the game's scripts ([economy.md](../economy.md)) | the scripts run as they are |
| Panic about a casualty | others within 10 m | recovered code, 0x82301990 | the same, killed or knocked down |
| Panic about an impact | everyone within 20 m of a round's or blast's impact, forced | recovered code, 0x823052A0, queue 0x83175048 | the same; rounds' impacts were missing |
| How the reach is measured | on the ground plane | recovered code, 0x82304D28 | the same; it was in three dimensions |
| Lines at an impact or a shot | each within 20 m posts `Impact` (0xA9FC5F87, 50 m) or 0x937AB3BB | recovered code, 0x823052A0, 0x82305438 | posted from the person's own chatter table |
| Lines of the struck | `Damage` 0xF4434ADE hurt, `Destroy` 0x8AE3D3BD killed, 50 m | recovered code, 0x822882C0, read for PR 1654; not read again | posted, about themselves |
| Which line is heard | one at a time, each holding 15 s | recovered code, [chatter-manager.md](../chatter-manager.md) | as before: most of a crowd's lines are dropped |

## Inferred or invented

- **Port's rule:** one person costs her once. The scripts' watch on
  `ObjectDeath` of `"civ && human"` has the same `ResolveCivCasualty` as its
  handler, so a labelled civilian could be charged by both. Whether the 360
  charges twice is **Unknown**. Here the faction
  manager's own watch, known by the module its function runs in, hears of no
  killer for one it was told of already (`m2-game` `events.rs`). Other
  scripts' watches on civilians still hear who did it.
- **Inferred:** one who dies while down counts as they die. The meter stands
  still while limp (0x822D9990), but the scripts' own watch charges for the
  death. Spawned people have no labelled object of their own to die, so the
  port makes the script's call itself.
- **Inferred:** the dead are not knocked down. Whether `FakeDead` still starts
  on the hit that killed them is not traced.
- **Inferred:** `Civ` is read only from an object that is a person's (it has
  `Civ` or `Human`). Without one: no faction, no soldier and not placed for
  the scripts. An unlabelled character placed for the scripts is still worn
  down and knocked down as before (#1760's test needs it), but costs nothing.
- **Inferred:** one seated who panics leaves the seat and runs. How the 360
  gets them up is not traced.
- **Inferred:** she is the second object of the line of someone she struck;
  a civilian's speaker tag is `Civ`; the shot's line carries 50 m.
- **Inferred:** those within 10 m of a casualty run at once, as before. They
  are now flagged for the long flee as well, with its 60% a choice.
- **Port's rule:** a casualty by fire, a collapse or a moving prop is nobody's,
  labelled or not, and costs nothing, even where she lit the fire. Other
  scripts' watches still hear her as the killer, as before.
  The port doesn't keep who caused those. The 360's attacker for them is not
  traced here.
- **Invented, kept:** the stand-in scream as someone starts to run
  (`sound::CIVILIANS`), now tried only after the tables' own lines of its
  priority. No line that the 360 posts as a flight starts is recorded.

## Still different or unknown

- Whether the civilians' templates name a chatter table, and whether its lines
  answer these events, needs the game's data. The log says `voice: "..."'s own
  chatter table: N sets`. With 0, only the stand-in scream is heard. What the
  360 names as the target of the `Impact` and shot lines is not traced, so a
  line that tests one is not said.
- A soldier's shot frightens nobody where he stands, though his rounds'
  impacts do. The 360 frightens those within 20 m of any shooter (0x82305438).
- The pedestrians' own `FakeDead` meter, max(40, health) (0x82301C00), is not
  ported. It would call `ResolveCivCasualty` too.
- The forced and unforced order of `AIPed_AlertNear` (0x82304D28): PR 1654 read
  it as unforced alerts working only within 10 s **after** a forced one, the
  opposite of civilians.md and the port. Not confirmed at instruction level.
- One of the chair civilians at PR 1654's test spot stands inside furniture on
  leaving the seat and cannot run.
- Placed people the layers hold for the scripts never panic. The 360 gives the
  pedestrian brain to population kind 3 only (0x822F9F38). Not traced for
  layer-placed people.
- `WatchPanic` within 30 m starts only from the long flee, not from the short
  run at once.

## Verification

Tests, synthetic data only. `npc.rs`:
`a_civilian_killed_is_one_casualty_and_those_near_panic`,
`a_casualty_is_to_the_account_of_the_hit_that_made_it`,
`a_civilian_costs_her_once_however_they_die`,
`a_run_over_and_a_blast_make_casualties_too`,
`the_scripts_people_and_soldiers_are_no_casualties`,
`civilians_cry_out_from_their_own_tables`,
`a_seated_civilian_who_panics_gets_up_and_runs`. `combat.rs`:
`a_round_that_kills_a_civilian_is_the_shooters_casualty`,
`a_labelled_civilian_no_one_killed_costs_nothing`. `mission.rs`:
`a_civilian_she_kills_costs_her_once`, on a stand-in faction manager.

Play check: in the city, shoot one civilian from close by and one from over
20 m away, run one over, and catch one with a grenade. Those near should run,
and a scream or line should be heard (one at a time, 15 s apart). The cash
should fall by 5,000 for each kill. Keep the log's `casualty:` lines, one a
casualty: who, how, whose, the penalty with the cash before and after, whether
their line was posted, and how many within 10 m ran.
