# ChiCon051 and AllCon053: the bot stands by the outpost

Night run of 2026-12-26 on main `96d0e755`. Both runs were stopped as `stuck`
(no objective change for 633 and 639 s). **One shared cause, in the bot.**
The logs show no fault of the game's scripts.

## The cause

Lines are of `crates/m2-alpha/src/autoplay.rs` as this change leaves it.

1. A soldier fighting her within 30 m comes before the contract's goal
   (`DEFEND`, line 224; `choose`, line 2763).
2. With no clear shot she makes for a spot to see him from (`shoot`, line
   4458). If she makes no headway for 25 s (`HOP_AFTER`, line 398) she hops
   there (`headway`, line 6672).
3. Each change of goal began that count anew (`fresh_headway` in `step`, line
   1883).

In both runs the same fight was broken off and taken up again before 25 s,
over and over, so the hop never came. She did not get to the spot, and the
moments between fights were too short to get away.

| | ChiCon051 | AllCon053 |
|---|---|---|
| Period | 218.1 s to the end, 762.5 s (544 s) | 524.1 s to the end, 977.6 s (454 s) |
| Stands by | (-1876.6, 16.2, 1043.9) | (-1371.4, -34.5, 161.0) to (-1373.8, -33.7, 161.5) |
| Fights a guard at | (-1890.3, 25.4, 1035.2), 19 m off | (-1345.7, -27.1, 153.1), 30 m off |
| Makes for | (-1881.7, 15.3, 1040.2), 6 m off | (-1368.2, -27.8, 166.1), 6 to 7 m off and 6 to 7 m up |
| Fights begun, broken off | 37, 36; the last runs at the end | 63, 62; the last runs at the end |
| A broken-off fight lasts | 14.0 to 14.1 s | 6.8 to 7.6 s |
| Between fights | 1.0 to 1.2 s | 0.2 to 0.8 s |
| What breaks it off | the guard is `done investigating` just before, 36 of 36 times, and no longer alert | she is over the 30 m: 29.97 to 30.08 m off as it ends (from positions logged to 0.1 m) |
| Goal between | taking the outpost, 133 m off | stepping out to throw the smoke, 25 m off |
| Rounds fired meanwhile | 0 | 0 |

### ChiCon051, one round of 36

Log lines, shortened (`..`):

```
autoplay 581.1 s: fighting back a soldier 19 m off, from [-1876.6, 16.2, 1043.9]
autoplay 595.1 s: at [-1876.6, 16.2, 1043.9], .. fighting back a soldier 19 m off; closest 6 m, 14 s ago; .. blocked 14.0 s, vantage Some(Vec3(-1881.6818, 15.323841, 1040.1897)), 1 tried, target at [-1890.3, 25.4, 1035.2]; ..
people: 000e6c13 done investigating (calls out)
autoplay 595.2 s: taking the outpost .. 133 m off, from [-1876.6, 16.2, 1043.9]
autoplay 596.2 s: fighting back a soldier 19 m off, from [-1876.6, 16.2, 1043.9]
```

`14 s ago` is the count. It is never higher, as the next fight starts it from
0. The guard's fight ends in `crates/m2-alpha/src/npc.rs`: done investigating
(line 5329) he is calmed (line 6398) and no longer `alert`, which `choose`
asks for.

### AllCon053, one round of 62

```
autoplay 963.2 s: fighting back a soldier 30 m off, from [-1373.6, -34.3, 161.4]
autoplay 967.1 s: at [-1371.4, -33.6, 161.0], .. fighting back a soldier 30 m off; closest 6 m, 4 s ago; .. vantage Some(Vec3(-1368.2494, -27.755053, 166.06906)), 3 tried, target at [-1345.7, -27.1, 153.1]; ..
autoplay 970.1 s: stepping out to throw by the outpost .., from [-1373.8, -33.7, 161.5]
autoplay 970.4 s: fighting back a soldier 30 m off, from [-1373.6, -34.3, 161.5]
```

### What the contracts still needed

Both contract scripts ask for 6 soldiers at the point (`nStartingHealth` in
their config). AllCon053's outpost had taken 2 (`health 4/6 .. done 2` in its
census line), so it waited for her to call more in. ChiCon051's had none
(`health 6/6`): she calls them in within 20 m of the point (`OUTPOST_NEAR`,
line 750). The nearest position logged is 54 m from it, in passing at 144.7 s,
and she stood 133 m off.

## Why not every night

The night before (main `ebb675b7`) both finished. In ChiCon051 she fought the
same guard for the same spot, and that fight was not broken off:

```
autoplay 226.0 s: no headway for 25 s at [-1880.0, 16.2, 1047.4] (fighting back a soldier 29 m off): hopped to [-1881.7, 15.3, 1040.2]
```

The hop was 7 m, and she shot him dead 7 s later. AllCon053 hopped out of
fights three times, at 331.8 and 415.5 s by the same 25 s and at 365.2 s by
the 20 s without coming nearer on foot (`WANDER`). So whether a fight is
broken off in time differs from night to night, and with the old count a run
that fell into the pattern did not get out of it.

## The change

`BrokenOff` (line 1193, used in `step` at line 1874): a fight taken up
again with the same soldier, for the same spot, and within 4 m
(`HEADWAY_MOVE`) of where it was broken off goes on counting. The time between
is left out. On these timings the hop comes in ChiCon051's second fight and
AllCon053's fourth. A fight not broken off, one with another soldier or for
another spot, and every other goal count as before.

Test: `a_fight_broken_off_again_and_again_still_comes_to_a_hop` plays both
patterns on made-up places.

## Against the mapped notes

The bot has no counterpart in the original. Its limits are invented, and no
behaviour of the game was changed.

- **Outposts:** [usables.md](fidelity/usables.md) (and its rows in
  [coverage.md](coverage.md)) say outposts are run by the game's scripts, with
  no engine system behind them. The port runs those scripts. No difference
  found.
- **The guard's investigating:** [ai-planner.md](fidelity/ai-planner.md) lists
  the task, `HumanInvestigate` (step 0x822B49C8). The port has it in
  `crates/m2-engine/src/ai_investigate.rs`. That a soldier who hears her
  without seeing her starts it is inferred there already (`npc.rs`, line
  5291). Its 14 s here were not compared with the original.

## Not shown

- **What holds her in place.** The logs give the spot, not the obstacle. In
  ChiCon051 she runs, sidesteps and jumps for nine minutes, and the positions
  logged every 15 s stay within 1.2 m of (-1876.6, 1043.9), at most 1.9 m from
  each other. Whether a player could be caught there too is open: a player can
  turn back, which the bot does not try. A hop on foot now logs
  `stuck on foot:` with what stands in her way at three heights, so the next
  such hop can tell.
- That the two contracts now finish. After the hop she still has to win the
  fight and call the soldiers in. The next night run shows it.

## Seen, not changed

After a hop to such a spot she often gives it up at once, before she has aimed
from it: the count of 4 s without a clear shot (`BLOCKED`) runs on while she
walks there (AllCon053 at 367, 417, 468 and 517 s). It costs her spots but
did not cause these stalls.
