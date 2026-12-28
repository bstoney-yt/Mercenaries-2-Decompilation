# OilCon052: the bot sits in a vehicle by the outpost

Night run of 2026-12-28 on main `bf71552c`, stopped as `stuck`. **The stall
is the bot's fault, twice over.** The log also shows a fault of the game: a
soldier brought in was ordered out in mid-air and died of the fall.

## What the objective waited for

"Capture outpost" (`OilJob005_CapturePt2`) starts at 3 health and is taken at
0. By the outpost script (recovered data: its `HealthChange`,
`RusherGoalFulfilled` and `CallForRushers`), an attacker's soldier who gets to
the point takes 1 off, a defender's puts 1 back up to the 3, each soldier
counts once, and soldiers are looked for within 50 m. Nobody has to be killed.

| Time | What happened |
|---|---|
| 558.3 s | She calls in the UP soldiers, on foot. The smoke lands, a helicopter brings three |
| about 570 s | The first soldier (`4000028c`) gets out 7.47 m up, falls and dies (log lines 20194 and 20222): [a fault of the port](fidelity/gaps/delivered-soldiers-out-in-mid-air.md), fixed with this |
| to 581 s | The second gets out 1.3 m up, runs, and is logged dead 2.1 s later, not of a fall. The third gets out as it lands (line 20325) and gets there |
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
  menu or view up is theirs, though it shuts them. Nor is the press that gets
  her out of a vehicle left over for a hijack (seen in the code, not in a log).
- `physics_kinds` (`crates/m2-alpha/src/mission.rs`): the scripts are told a
  delivery helicopter is one, so the outpost leaves its riders aboard.

Tests: `she_gets_out_of_her_vehicle_by_an_outposts_flag`,
`autoplays_pick_from_the_support_menu_starts_no_hijack`,
`autoplays_press_to_get_out_starts_no_hijack` and
`a_delivery_helicopter_is_a_helicopter_to_the_scripts`.

## Why other nights finished

The run of 2026-12-25 (main `ebb675b7`, folder `bot-logs-20261225b`) had no
hijack. She stayed on foot, called the soldiers in five times and finished at
1044 s, though one of each three fell to their death there too. With all three
alive an outpost at 3 can fall to one call. Both faults of the
bot were already in the old bot's build of December 18 (`b88da574`), so what differs is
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
  them. The port runs those scripts, and the counts above follow them. It
  answered one of their questions wrongly: what kind of vehicle a delivery
  helicopter is (`Object.GetPhysicsType`, 0x82331E30). Fixed.
- **The use key under the menu:** [player-slot.md](fidelity/player-slot.md)
  has the menu keep the face buttons (recovered code, mask 0x101FFE,
  0x82374E98), so a press there starts no hijack. The game followed that; the
  bot's harness did not, and now does.
- The bot has no counterpart in the original; its 15 m is invented.

## Not shown

- That the contract now finishes. The next night run shows it.
- Why the M113 stood by her throwing spot.
- At what height the original's soldiers get out: not compared.
