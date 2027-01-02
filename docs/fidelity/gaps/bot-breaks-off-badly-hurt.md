# The playtest bot fought on when badly hurt

Changed 2027-01-01; not yet played.

Class: none. This is the project's test tool, not the game. The bot has no
counterpart in the original, so its rule and all its numbers are **invented**.
No one is healed or hurt differently.

## The fault

`Autoplay::choose` looked at her health only to want a health pickup. In the
bot's logs of 2026-12-28 to 31, 28 deaths in 16 runs were counted; in 15 of
them her health had been 35 or less for 16 s or more (sampled every 15 s).
Contracts: PmcCon001, PmcCon003, OilCon001, OilCon002, GurCon005, AllCon002,
ChiCon001, ChiCon050.

## The rule now (`crates/m2-alpha/src/autoplay/cover.rs`)

- **Starts** on foot, at 35% of her whole health or less, when a soldier on to
  her sees her from within 60 m, or when she lost health in the last 3 s with
  someone on to her within 120 m.
- **Where:** the nearest spot, up to 26 m off, she can walk to and stand on
  that the nearest eight on to her (soldiers, and crews of vehicles that fight
  her) have no sight line to, inside the regions the scripts keep her in. She
  looks again each second and moves on if she is seen or struck there.
- **Health pickups** are fetched while she hides, unless someone on to her is
  nearer to them. Two things differ from when she does not hide: never farther
  off than 30 m (else up to 250 m when nothing presses), and also while a
  countdown of the scripts' runs (else not). Which ones she takes is as before.
- **Ends** at 60% of her health: she goes back to what she was at.
- **Gives up** when her health has not risen for 20 s, counted from her last hit
  if that came later (then no more hiding until it rises), after 75 s, or with no spot left. She fights on for at least 30 s.
  With no cover from the start she fights on and looks again every 3 s.

Not in a vehicle, swimming, in an HQ, in a race, or with a delivery's smoke in
her hand.

## The health rule it relies on

| What | Source | Level |
|---|---|---|
| 7.5 s after her last loss of health a tick adds 3% of what she is missing, raised to 1 if that is less. The next comes after max(2.5 / that 3%, 0.3) s, by the 3% before it is raised: with 10 missing, 8.3 s. In survival mode the wait is 4 s | The hero script, module 51728909 ([death.md](../death.md)); it runs when loaded (`Combat::scripted_health`) | Recovered data (read there, not again here) |
| The same without the scripts | `Combat::heal` in `combat.rs` (`REGEN_AFTER`, `HEAL_SHARE`, `HEAL_PACE`, `HEAL_SOONEST`) | Same source |
| The engine heals no player over time | 0x822889F8 and the readers of `RuntimeHealth` ([death.md](../death.md)) | Recovered code for what was read; that the script alone heals is inferred |
| A hit during the 3 s after survival mode starts no heal timer | The hero script ([death.md](../death.md)) | Recovered data. One way healing may not come, so the bot gives up |

Worked out from that rule, not measured: from 20 to 60 of 100 takes some 40 s,
from 3 some 47 s (both with the 7.5 s before the first tick), from 60 on to 90
another 110 s. So she goes back at 60%.

## Open

- Not played. Whether it finishes more contracts is not known. Look at the eight
  above, for the lines "hiding at", "hiding over after" and "found at her cover".
- Time: each spell takes up to 75 s of a contract's time, also under a running
  countdown of the scripts'.
- Someone following her is not thought of: they come along as they can.
- On an exposed seat (a motorbike) she can be hurt too and does not hide.
