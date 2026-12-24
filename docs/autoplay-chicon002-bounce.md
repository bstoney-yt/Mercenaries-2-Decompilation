# ChiCon002: the bot bounces between two spots (cause not shown)

The run of 2026-12-23 on main at `2eceef15`. **The cause is not shown, so no
code changed.** This was worked from a summary of the run's log, not the log
itself, and without game data.

## What the run showed

- No objective or mission-state change for 615 s from 650 s. Open: Destroy
  the Maracaibo Bridge (0/3), the UP HQ and the UP Depot (0/15).
- From 739 to 1264 s she went to and fro between about
  `[901.4, 73.1, -443.9]` (A) and `[885.6, 66.9, -461.1]` (B), with 13 hops.
- The tutorial box read "Kill gunner to hijack tank" from 117 s until past
  478 s.

A and B are 23.4 m apart on the flat, and A is 6.2 m above B. The summary does
not say what her goal was, which way each hop went, or whether she was on
foot.

## A second run did not bounce

A run of 2026-12-24, also at `2eceef15`, was reported during review (its log
was not read either). It played the full 1500 s without completing the
contract, with the Maracaibo Bridge objective open again, and showed no to
and fro. It had 4 hops (at 300.8, 531.1, 1174.4 and 1198.9 s) and one still
stretch of 62.3 s from 468.8 s at about `[-2269.6, -15.6, 602.7]`.

So the bounce does not happen on every run, and fixing it must not be taken to
make the contract finish.

## Ruled out

- That the bounce is bound to happen in ChiCon002 at this commit (the second
  run).
- Nothing about its cause. The positions and the hop count alone do not
  exclude any of the hop paths below, or the tank.

## What the code says

All lines are in `crates/m2-alpha/src/autoplay.rs` at `2eceef15`.

A hop goes up to `HOP` = 25 m (line 416), so one hop can cross from A to B or
back. Whether the hops did that, or she walked one of the legs, is not known.

13 hops in 525 s is one about every 40 s. That is longer than each of the
timers below, so the rate does not pick one out.

| hop path | when | lines |
|---|---|---|
| stuck timer (`headway`) | no headway for `HOP_AFTER` = 25 s; on foot with a place goal within `HOP_NEAR` = 40 m, `HOP_AFTER_BOAT` = **8 s** | 6492-6507, 7521 |
| walk rule | on foot, not 3 m nearer the goal as the crow flies for `WANDER` = 20 s | 3773-3809 |
| arrived, goal overhead | within the goal's reach on the flat, the goal more than 4 m above her, 6 s after arriving | 3811-3815 |
| action prompt not offered | arrived, and the object more than 2.5 m above or below her; once per object until another one takes its place | 2298-2312 |
| swim out | two banks given up while swimming; it moves her itself, without `hop` | 5287-5298 |

A goal at A or B would put her within 40 m at the other, so the 8 s timer may
be the one that applies. It covers goals that are places (reach, blow up,
use), not a vehicle to board.

A is 6.2 m above B, so from B a goal at A's height meets the height test of
both of the two arrival paths.

## Candidates, none confirmed

1. **The road-point rule and the hop taking turns** (`walk`, lines
   3794-3809). On a way by road (taken for a goal 800 m or more off and kept
   until within 500 m, `by_road`, line 6129), the walk rule passes a road
   point over at one firing and hops at the next if she is still within
   `WANDER_LEFT` = 60 m. That is one hop every 40 s by itself, which fits the
   count, but the fit is arithmetic only. Without a way by road there is
   nothing to pass over (`pass_road_point`, lines 6582-6587), and it hops
   every 20 s.
2. **A hop up to a goal overhead** (lines 3811-3815). She walks down or falls
   back to B, arrives under the goal again, and hops up again.
3. **A hop back that is not refused** (`oscillation`, lines 8319-8327). The
   guard against hopping back where the last hop started only works with a
   road point to go on to. Without one, hops can go A to B to A for as long as
   the goal stays. This is on purpose: refusing the hop back once left her
   wedged for 634 s (comment at line 6610).
4. **A goal that changes between the two spots** (lines 1740-1771). Each
   change restarts the headway timer and drops the planned way.
5. **The tank.** The box was still showing past 478 s; when it stopped is not
   known. Draft PR #1437, which was not in the run, changes this case: she
   leaves a tank after 40 rifle rounds at its hatch gunner.

The draft PRs #1422, #1427, #1435, #1437 and #1471 do not change `hop`,
`headway`, `oscillation` or the walk rule.

A headless test of any one candidate would show that the code can do that, not
that this run did it, so none was added.

## What is needed

The log of the **2026-12-23** run: a rerun may not bounce. From
`ChiCon002\ChiCon002.err` in that night's folder, the lines from about 650 s to
1270 s. This takes them:

```powershell
Select-String -Path ChiCon002\ChiCon002.err -Pattern '^autoplay' |
  Where-Object { $_.Line -match '^autoplay (?:tally |checks )?([\d.]+) s' -and [double]$Matches[1] -ge 650 -and [double]$Matches[1] -le 1270 } |
  ForEach-Object Line | Set-Content -Encoding utf8 ChiCon002-bounce.txt
```

The file holds game text, so keep it private and do not commit it.

Every hop path ends in a `hopped to` line, so read what comes before it:

| lines in the file | what they point to |
|---|---|
| `no nearer ... on foot`, then `the ground's way: road point` and `hopped to` in turn | candidate 1 |
| `no nearer ... on foot` before each `hopped to`, no `road point` lines | the walk rule without a way by road |
| `no headway for 6 s` or a little more, no `no nearer` line before it, the goal above her | candidate 2 |
| `no prompt offered`, then `hopped to` | the action prompt path |
| `no way out at`, then `hopped to` | the swim out |
| `no headway for 8 s` or `25 s`, no line above before it | the stuck timer |
| `hopped to` going from A to B and back | candidate 3, together with whichever path made the hops |
| `autoplay <t> s: <goal>, from [...]` alternating | candidate 4 |
| one goal naming the tank, `exposed rider` or `hijack not in reach` | candidate 5 |

The `hopped to` and goal lines also give the places a headless test needs: the
goal, and where she stood. The ground between A and B may still have to come
from a run with the game data.
