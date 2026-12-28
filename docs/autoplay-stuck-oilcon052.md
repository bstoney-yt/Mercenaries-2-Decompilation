# OilCon052: the bot sits in a vehicle by the outpost

Night run of 2026-12-28 on main `bf71552c`, stopped as `stuck`. **The cause
is in the bot, twice over.** The log shows no fault of the game's scripts.

## What the objective waited for

"Capture outpost" (`OilJob005_CapturePt2`) starts at 3 health and is taken at
0. By the outpost script (recovered data: its `HealthChange`,
`RusherGoalFulfilled` and `CallForRushers`), an attacker's soldier who gets to
the point takes 1 off, a defender's puts 1 back up to the 3, each soldier
counts once, and soldiers are looked for within 50 m. Nobody has to be killed.

| Time | What happened |
|---|---|
| 558.3 s | She calls in the UP soldiers, on foot. The smoke lands, a helicopter brings three |
| 570 to 581 s | All three run for the point. One gets there, one is logged dead on the way, the third's marker goes after 1.2 s |
| 584 to 593 s | A VZ soldier (`0xd056e`) runs there too and arrives |
| from 599 s | Census: `health 3/3 .. done 2`. One each way, so back to the start |
| 621.2 s | She calls the soldiers in again. The same key press starts the hijack of an M113 5.4 m off |
| 631.0 s | The M113 is hers. The smoke is in hand, not thrown |
| 646.1 s to the end | She sits in it 2 to 3 m from the flag. No soldiers left to run, none called |

She aimed at nothing in that time: the goal stays `taking the outpost`, and
from 736 s `no soldier fighting`.

## The causes

1. **Never out of the vehicle.** The rule to get out within 15 m of the flag
   (`FLAG_ON_FOOT`, 2026-10-19) stood at the end of `choose`. Since `13bec266`
   (2026-10-20) the outpost's own branch higher up always returned first, so
   the rule never ran. That branch calls soldiers in only on foot.
2. **One press, two uses.** The use key that takes the support menu's item
   shuts the menu in that same step. The test harness asked after the step
   whether the menu had the keys, found it shut, and pressed use again for the
   hijack.

## The change

- `choose` (`crates/m2-alpha/src/autoplay.rs`): the rule now stands in the
  outpost's branch. Not for a helicopter, which has its own rule, nor for a
  boat over deep water.
- `step_leaving_use` (`crates/m2-alpha/src/main.rs`): a press made with the
  menu or view up is theirs, though it shuts them.

Tests: `she_gets_out_of_her_vehicle_by_an_outposts_flag` and
`autoplays_pick_from_the_support_menu_starts_no_hijack`.

## Why other nights finished

The run of 2026-12-25 (main `ebb675b7`) had no hijack. She stayed on foot,
called the soldiers in several times and finished at 1044 s. Both faults were
already in the old bot's build of December 18 (`b88da574`), so what differs is
most likely whether an M113 stands in reach as she calls (inferred: that
night's log was not at hand).

## The failed throw at 558 s

Not the cause: the smoke flew, landed and brought the soldiers. The check
fails because the smoke was in her right hand while her left was the raised
one. The port picks the hand by the item's `bCook`, as the 360 does (recovered
code, 0x8227F1C8, [kit.md](fidelity/kit.md)). Whether the clip or the check is
wrong was not looked into. On 2026-12-25 the same check failed as the smoke
had no model in her hand.

## Against the mapped notes

- **Outposts:** [usables.md](fidelity/usables.md) says the game's scripts run
  them. The port runs those scripts, and the counts above follow them. No
  difference found.
- **The use key under the menu:** [player-slot.md](fidelity/player-slot.md)
  has the menu keep the face buttons (recovered code, mask 0x101FFE,
  0x82374E98), so a press there starts no hijack. The game followed that; the
  bot's harness did not, and now does.
- The bot has no counterpart in the original; its 15 m is invented. No
  behaviour of the game was changed.

## Not shown

- That the contract now finishes. The next night run shows it.
- Why the M113 stood by her throwing spot.
