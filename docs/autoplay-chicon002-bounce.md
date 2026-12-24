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

A and B are 23.4 m apart on the flat and 6.2 m in height. The summary does
not say what her goal was, which way each hop went, or whether she was on
foot.

## What the numbers and the code say

All lines are in `crates/m2-alpha/src/autoplay.rs` at `2eceef15`.

- A hop goes up to `HOP` = 25 m (line 416), so one hop can cross from A to B
  or back. Whether the hops did that, or she walked one of the legs, is not
  known.
- 13 hops in 525 s is one about every 40 s. That is longer than either stuck
  timer: `HOP_AFTER` 25 s (line 397, `headway`) and `WANDER` 20 s (line 429,
  `walk`).
- The five open draft PRs that change the bot (#1422, #1427, #1435, #1437,
  #1471) do not change `hop`, `headway`, `oscillation` or the `walk` rule
  below.

## Candidates, none confirmed

1. **The road-point rule and the hop taking turns** (`walk`, lines
   3794-3809). On foot, on a way by road (taken for a goal 800 m or more off
   and kept until within 500 m, `by_road`, line 6129), and not coming 3 m nearer the goal as the crow
   flies, she passes a road point over at one 20 s firing and hops at the
   next if she is still within `WANDER_LEFT` = 60 m. A and B are both well
   inside that. On its own this rule hops once every 40 s, which fits the
   count. The 25 s timer and goal changes can disturb it, so the fit is
   arithmetic only.
2. **A hop back that is not refused** (`oscillation`, lines 8319-8327). The
   guard against hopping back where the last hop started only works with a
   road point to go on to. Without one, hops can go A to B to A for as long
   as the goal stays. This is on purpose: refusing the hop back once left her
   wedged for 634 s (comment at line 6610).
3. **A goal that changes between the two spots** (lines 1740-1771). Each
   change restarts the headway timer and drops the planned way. The goal is
   not in the summary.

The tank box ends some 260 s before the bouncing starts, so it is not by
itself a sign that the hijack was still her goal at 739 s. Nothing here rules
the tank out either.

A headless test of any one candidate would show that the code can do that,
not that this run did it, so none was added.

## What is needed

The lines of `ChiCon002\ChiCon002.err` in the night's folder from about 650 s
to 1270 s. This takes them:

```powershell
Select-String -Path ChiCon002\ChiCon002.err -Pattern '^autoplay' |
  Where-Object { $_.Line -match '^autoplay (?:tally |checks )?([\d.]+) s' -and [double]$Matches[1] -ge 650 -and [double]$Matches[1] -le 1270 } |
  ForEach-Object Line | Set-Content -Encoding utf8 ChiCon002-bounce.txt
```

The file holds game text, so keep it private and do not commit it.

| lines in it | what they point to |
|---|---|
| `no nearer ... on foot` every 20 s, with `the ground's way: road point` and `hopped to` in turn | candidate 1 |
| `hopped to` going from A to B and back, no `road point` lines | candidate 2 |
| `autoplay <t> s: <goal>, from [...]` alternating | candidate 3 |
| one goal naming the tank, `hijack not in reach` | the hijack |

The `hopped to` and goal lines also give the places a headless test needs: the
goal, and where she stood. The ground between A and B may still have to come
from a run with the game data.
