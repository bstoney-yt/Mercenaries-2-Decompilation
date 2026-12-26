# Pursuers waiting on foot go once nobody sees them

Added 2026-12-25. For this subject it replaces the "not ported" half of
[GAPS.md](../GAPS.md) port-queue rank 12 and row 37. The mapped rules are in
[pursuit-units-and-sm-instances.md](../pursuit-units-and-sm-instances.md)
and [population-density.md](../population-density.md) ("What a pursuit
sends"). Nothing new was read from the 360 program for this.

Class: Behavioral discrepancy. Priority: P3. Not play-checked.

## What the notes say, and the port

| Rule | The 360 | Level | The port |
|---|---|---|---|
| Who waits | A person sent as a car's or a tank's (spawn types 1 and 2), within the leash and not in a vehicle (0x82236588) | Recovered code | Those she puts out of a pursuit's car or tank (`Npc::out_of`, `People::prune_waiting`): the only way one gets out alive in the port |
| Who goes | One no player sees, past 100 m (`PursuitWaiting_Prune` 0x82236D40) | Recovered code | `pursuit_units::cleared_unseen`, now called |
| A full list | Its unseen go at any distance (`PursuitWaiting_PruneAll` 0x82236E08); each of five lists holds 64 | Recovered code | `pursuit_units::pruned` |
| Which list | The notes do not say what the five are | Inferred: one a spawn type | The cars' and the tanks' fill apart |
| Seen | A 5 m sight check (`Pursuer_CanDespawn` 0x82236718) | Recovered code; the shape is not in the notes | Inferred: a ball of 5 m radius in the view last drawn, walls or not, as the passers-by's. With no view yet, all are seen |
| When | Each pursuit tick, after the leash (0x822371F8) | Recovered code | Each step, pursuit or not, as the port's leash |
| Leaving otherwise | Not in the notes | Inferred | The dead no longer wait |

A soldier who took a car himself to chase her was not sent by the pursuit,
so he never waits (Inferred).

## What a player sees

Little. Before, one put out of a seat stayed until he hibernated, about
150 m off (1.2 x 120 m, and 7 m), seen or not. Now a pursuit car's or tank's
man goes past 100 m once out of view. That distance rule still takes a seen
one, as it does everybody.

## Still not ported, or not known

- The crew of a pursuit's car or tank does not get out by itself, so the
  list holds only those she puts out. When the 360's do is not in the notes.
- A tank or car taken by a hijack script leaves nobody on foot until
  draft 1765, whose exits go through the same `put_out` and so will wait.
- Whether the leash (200 m) also takes waiting ones, whether one leaves the
  list by boarding again, and what happens to a 65th while all 64 are seen.
  In the port a 65th just waits too.
- Whether waiting ones count as out when the next send is decided. The
  port's count goes by its vehicles, and is unchanged.
- The hunt order for waiting ones (goal 0x15): those put out do what they
  did before.
- Men, boats' crews and the transports' soldiers are not spawn types 1 and
  2 and do not wait.

To settle these: 0x82236588 (what it appends to, and which lists it walks),
0x82236E08's caller, and 0x82236718's test.

## Tests

`m2-engine` `pursuit_units.rs`: `pursuers_are_leashed_and_unseen_ones_cleared`,
`a_cars_and_a_tanks_own_wait`, `a_full_list_clears_its_unseen_near_ones_too`.
`m2-alpha` `game.rs`, through `Game::step` with no world loaded:
`the_games_step_prunes_a_pursuits_unseen_waiting_people`,
`a_waiting_pursuer_goes_once_she_looks_away`.

## Play check

Get a pursuit that sends cars, stop one and take it with the use key, so a
crew member stands by the door. Drive off with the camera ahead. Past 100 m
the log says `pursuers: one out of a pursuit's Car waits unseen, ... removed`.
Do it again looking back at him: he stays past 100 m while in view, until
about 150 m.
