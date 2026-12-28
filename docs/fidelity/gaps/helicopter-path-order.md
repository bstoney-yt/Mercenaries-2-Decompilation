# A helicopter sent along a path

Added 2026-12-28. For this subject it replaces what [GAPS.md](../GAPS.md)
says of a helicopter's `PathMove` in its `Ai.Goal` orders entry ("it fails
at once"). Evidence levels are those of [the fidelity README](../README.md).
Addresses are the 360's.

**Behavioral discrepancy, corrected in code, not yet played.** JetCon001's
script sends the pilot of its attack helicopter along a path (from the
nearest point, one way, `Haste` 1), and the goal's callback, whatever the
result, then sets them on the player. The port refused the first order, so
the helicopter went for her at once from where it stood.

## What it does

| | Original | Level | Ours |
|---|---|---|---|
| The plan | The goal's reader 0x8230EB48 posts goal 7 with a task list at its +0x1C; 0x822DC468 passes the list on. `MindPathMove` needs bit 25 (at the destination), which `Mind_BuildWorldState` 0x822E97F0 never sets, so `HeliMove` always comes before it and `HeliTakeoff` before that when it is not in the air | Recovered code. That the list holds `MindPathMove` alone is **Inferred** (its address was read, not its contents) | The same three legs |
| Taking off | `HeliTakeoff` 0x822AF2F8: full climb until 10 m over the ground | Recovered code | The port's existing `take_off` |
| To the start | `HeliMove` 0x822AEF08: flat out round what is in its way, at least `MinAltitude` over the ground there, facing its way when over 3 m off across; done under 2 m | Recovered code | The same |
| Speed | 50 m/s times the factor (0x822B4538): `Haste` when over 0 (0x822B4908), else what the mind has, 0.4 from its set-up (0x822BDAD0); asked as a share of its fastest ahead, so it can be over 1 (0x822AE970) | Recovered code | The same, but always 0.4 without a `Haste` |
| On the path | Straight at the path follower's point, not slowing for it; facing along the path within half its width of it, at the point beyond its width, between the two in between (0x822D3798) | Recovered code | The same |
| Off the path | Further off than its larger side, past the path's own half width: it flies back round what is in its way (0x822AE970) | Recovered code | The same |
| How far ahead it looks | 0.75 of its width times 1 to 4 by its speed (0x822D3798); at first 1.5 times its length (0x822C1520) | Recovered code | The same |
| The path's half width | 0.7 of its width and 0.1 m (0x822C1390) | Recovered code | The same |
| Its slide | Smoothed on both flights (flag 0x02 of +0xD0, 0x822D34D8) | Recovered code | The same |
| The end | Less left along the path than half its wider side and 0.4 m (0x822BECB0, 0x822BE240) | Recovered code; **Inferred** for a helicopter whose model gives a value of its own | The same, 0.4 m always |
| `Loop`, `Bounce` | The path, or the path turned round, is put on the end of what it follows, and it goes on (0x822B4538) | Recovered code | The same |
| Failing | Not getting on for longer than the goal's `Timeout`, when that is over 0 (0x822B4538) | Recovered code | The same |
| The callback | 1 when done, 0 when failed (0x822D05C8; [lua-goals-event-queues-and-object-filters.md](../lua-goals-event-queues-and-object-filters.md)) | Recovered code | The same |

Not compared with the 360 running: no recording or Xenia measurement of a
helicopter on a path was made or found.

## Ours alone

- **Inferred:** the way between two of the path's points is a straight line,
  as for the port's cars; the 360's is a Hermite curve (0x822E6020), so ours
  turns more sharply at a point.
- **Inferred:** the box its sizes are read from is its hull's.
- **Inferred (existing):** once the path is over and until the next goal it
  holds where it is.
- **Invented:** a pilot whose helicopter is wrecked, or who is out of it,
  fails the goal at once (as the port's cars on a path do).
- **Inferred:** nothing moves while the helicopter is too far from the player
  to be loaded, as with the port's `Attack` order.

## Not ported

- Giving way when it touches something, a 10 m sidestep
  (`Heli_AvoidBlocked` 0x822AE888). None of the port's helicopter tasks has
  it.
- `Investigate`: with a target and a point to watch the 360 circles or hovers
  there (`TaskHeliIdle_Update` 0x822AEDB8). Ours goes on along the path.
- The speed factor and the smoothing flag an earlier task left in the mind.
- The pilot's own goals weighed against the script's (0x822B1780), as for
  every order.
- A path along roads (the store at 0x836541E8).
- A path for the pilot of a delivery under way, and for one who is aboard
  but does not fly: still refused, and logged.

## Tests

- `a_helicopters_pilot_flies_the_path_the_scripts_give` (`m2-alpha`
  `mission.rs`) gives the order by script. It fails with the old refusal.
- `m2-engine` `physics/heli_path_tests.rs`: start then path then end; off the
  ground first; speed with and without `Haste`; `Loop` and `Bounce`;
  `Timeout`.
- `a_pilot_who_leaves_their_helicopter_fails_its_path` (`gunships.rs`).

## Play check

JetCon001, up to where the attack helicopter comes in. It should take off if
it stands on the ground, fly to the path, follow it without stopping at its
points, and attack only after that. The log should have `flies ... along
path`, then `on its path: ToStart` and `Along`, `'s path: Done`, and then the
attack order. **Not established:** that the refusal is what held the test bot
up there; the refused goal's callback already ordered the attack.
