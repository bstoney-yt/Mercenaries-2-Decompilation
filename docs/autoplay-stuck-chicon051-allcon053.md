# ChiCon051 and AllCon053: the bot stands by the outpost

Night run of 2026-12-26 on main `96d0e755`. Both runs were stopped as `stuck`
(no objective change for 633 and 639 s). **One shared cause, in the bot.**
The game's scripts did nothing wrong that the logs show.

## The cause

A soldier fighting her within 30 m comes before the contract's goal
(`DEFEND` in `crates/m2-alpha/src/autoplay.rs`). With no clear shot she makes
for a spot to see him from, and if she comes no nearer for 25 s (`HOP_AFTER`)
she hops there. Each change of goal began that count anew
(`fresh_headway` in `Autoplay::step`). In both runs the same fight was broken
off and taken up again before 25 s, over and over, so the hop never came.
She could not get to the spot, and the moments between fights were too short
to get away.

| | ChiCon051 | AllCon053 |
|---|---|---|
| Stands at | (-1876.6, 16.2, 1043.9) from 218 s to the end, 762 s | by (-1373.6, -34.3, 161.5) from 524 s to the end, 978 s |
| Fights a guard at | (-1890.3, 25.4, 1035.2), 19 m off, one of a guard tower's | (-1345.7, -27.1, 153.1), 30 m off |
| Makes for | (-1881.7, 15.3, 1040.2), 6 m off | (-1368.2, -27.8, 166.1), 6 m off and 6.5 m up |
| A fight lasts | 14.0 to 14.1 s, 36 times | 6.8 to 7.6 s, 59 times |
| Between fights | 1.0 s | 0.2 to 0.8 s |
| What breaks it off | the guard is `done investigating` just before, 37 of 37 times, and no longer alert (`Npc::calm`) | she drifts over the 30 m: 29.97 to 30.08 m off as it ends |
| Goal between | taking the outpost, 133 m off | stepping out to throw the smoke, 25 m off |
| Rounds fired meanwhile | 0 | 0 |

AllCon053's outpost had taken 2 of the 6 soldiers it needs (its census line:
health 4 of 6), so it waited for her to call more in. ChiCon051's had none:
she never got near enough to call. Both contract scripts ask for 6
(`nStartingHealth`, from their config; the outpost scripts run as mapped in
[usables.md](fidelity/usables.md)).

## Why not chance alone

The night before (main `ebb675b7`) both finished. In ChiCon051 she fought the
same guard for the same spot, from 5 m away. That fight was not broken off:
the hop came at 25 s and he was dealt with 7 s later. AllCon053 had three such
hops. So whether the guard breaks the fight off in time is chance, and with
the old count a run that falls into the pattern did not get out of it. Which
nights fall into it can still differ.

## The change

`BrokenOff` in `autoplay.rs`: a fight taken up again with the same soldier,
for the same spot, and within 4 m (`HEADWAY_MOVE`) of where it was broken off
goes on counting. The time between is left out. The hop then comes in
ChiCon051's second fight and AllCon053's fourth. A fight not broken off, one
with another soldier or for another spot, and every other goal count as
before. This is bot tuning, not behaviour of the game.

Test: `a_fight_broken_off_again_and_again_still_comes_to_a_hop` plays both
patterns on made-up places.

## Not shown

- **What holds her in place.** The logs give the spot, not the obstacle. In
  ChiCon051 she runs, sidesteps and jumps for nine minutes within 0.3 m.
  Whether a player could be caught there too is open: a player can turn back,
  which the bot does not try. A hop on foot now logs `stuck on foot:` with
  what stands in her way at three heights, so the next night can tell.
- That the two contracts now finish. After the hop she still has to win the
  fight and call the soldiers in. The next night run shows it.

## Seen, not changed

After a hop to such a spot she often gives it up at once, before she has aimed
from it: the count of 4 s without a clear shot (`BLOCKED`) runs on while she
walks there (AllCon053 at 367, 417, 468 and 517 s). It costs her spots but
did not cause these stalls.
