# Why autoplay loses PmcCon013 and PmcCon018: what the code shows

Investigated 2026-12-23 on `main` at `2eceef15`, from the code and the
public text of issues #885, #890 and #1598. No game data and no run logs
were available. Line numbers are at that commit.

## Answer

**No shared cause is shown.** One separate limit is shown, for PmcCon013
only: the autoplay cannot do its task. Why the scripts cancelled either
contract, and why each run then stood still, is not known.

| | PmcCon013 (helicopter challenge) | PmcCon018 (airstrike challenge) |
|---|---|---|
| Latest cancel in the issues (12-18, `b88da57460`) | 330.9 s, 1 Continue (#885) | 71.6 s, 1 Continue (#1598) |
| Cancel on 12-23 (`2eceef15`) | time and reason not known | time and reason not known |
| Bot can do the task | **no** (below) | yes in part: it calls the strikes |

## PmcCon018's run log, read later

One `PmcCon018.err` from a run on `2eceef15` was read on 2026-12-24. Where
it differs from the rest of this note about PmcCon018, it is the newer
evidence. Times are seconds of autoplay; line numbers in this section are
at `f7e92765`. **No autoplay change is made**: why she stands is shown, but
not anything she could do differently that would save the contract.

### Why she stands at [2985.6, 16.6, -1341.2]

The roof is the boundary the script keeps her in, so she does not leave it
for the whole 28.0-76.6 s.

| Time | What the log and code show |
|---|---|
| 28.0-33.0 | her goal (the marker) is held at her bounds (`autoplay.rs:1009`); what the scripts score is struck only after `HELD_FOR`, 5 s (`autoplay.rs:8085-8100`) |
| 33.0-61.6 | strikes called from the roof, 98-116 m off (inside `LASER_FROM`, `autoplay.rs:8128`). Accepted at 33.0, 47.3 and 61.6; **refused** at 38.3, 41.3, 44.3, 52.5, 55.6 and 58.6 |
| 61.6-70.6 | the third laser does not end on `0x40000281` and no spot inside her bounds is found: three goes of 3 s (`autoplay.rs:5707-5734`), then another target |
| 70.6-73.6 | she fires on `0x40000291`; the contract is cancelled before its shell hits |
| 73.6-76.6 | the fanfare, then Continue |

A refusal is the script's `Commence` returning false
(`crates/m2-game/src/support.rs:140`); why it does is not logged. She asks
again every `STOCK_CALL_WAIT`, 3 s (`autoplay.rs:8219`), so the accepted
calls came 14.3 s apart and asking cost at most one such wait each.

### What cancels, and the clock

The stack is `PmcCon018:574` calling `Cancel` (`:951`) from an
`Event.TimerRelative`. When that timer was set, and for how long, is not
logged. The reading used above and in `autoplay.rs`, that the script counts
the score 15 s after the second strike, does not match these times as it
stands: the second strike was called at 47.3 and its shell hit at about
52.4, 21 s before the cancel. A timer of 15 s would have started at about
58.6; nothing in the log says what did.

### Ruled out: fewer goes at the third laser

Giving a scored target one go instead of three was tried and dropped.

- The "earn 60 points" objective had left the list at 59.7, before the
  third call. Whether a third strike counts at all is not known.
- She might fire about 6 s sooner; that this lands in time, or reaches the
  score, is not shown.
- The laser's ray also stops on people and vehicles, so one go would give a
  target up for good (`autoplay.rs:5749`) over something passing.

### Log lines needed for PmcCon018

1. The script's `Event.TimerRelative` when it is set: time and length.
2. The score as the script counts it, with times, and its own `print`s.
3. Each change of the objective list and of the HUD's objective text,
   saying whether the points objective was met, failed or only hidden.
4. Why `Commence` refused a call.
5. For each laser go that misses: what the ray ended on, and where.

## Shown: the autoplay cannot complete PmcCon013

The contract asks her to lift a load with a helicopter's winch and set it
down (`crates/m2-alpha/src/winch_check.rs:1-14`).

- The winch answers only `intent.trigger.next_explosive`
  (`crates/m2-alpha/src/game.rs:2089-2096`).
- The autoplay sets that in one place, on foot, to take up C4
  (`crates/m2-alpha/src/autoplay.rs:5190-5197`).
- With no race on, it gets out of a helicopter after 3 s
  (`autoplay.rs:1876-1917`). That is **not** for good: the branch that
  boards a vehicle the scripts mark does not look at the ones it left
  (`autoplay.rs:3171-3217`). If the scripts mark PmcCon013's helicopter,
  she gets out and goes straight back, over and over. Whether they do is
  not known.

Test: `a_helicopter_that_is_not_racing_is_left_with_its_winch_unused`
(`autoplay.rs`), headless. It shows the winch button never pressed, her
getting out, and her going back when the helicopter is marked.

So PmcCon013 cannot complete in a nightly run whatever else is fixed.
Closing this needs a new autoplay behaviour (fly to the load, winch it,
set it on a stack and hold still). That is a feature, all of it invented
bot tuning, and it can only be checked in play; it was not attempted.
This does **not** explain the cancel.

The return to a marked helicopter was left as it is. It is not known to
happen on this contract, stopping it would not let her complete, and the
same branch serves every contract's marked vehicles, among them ones she
left only because she could not reach their door.

## What can cancel

The only thing that cancels is the scripts calling `Pg.ContractCancelled`
(`crates/m2-game/src/api.rs:6873-6883`). It is counted and its Lua stack
logged at `crates/m2-alpha/src/mission.rs:5361-5372`; the autoplay
answers the fanfare at `crates/m2-alpha/src/main.rs:8431-8471`.

A script can call it from the callback of any of the port's 44 event
kinds (`crates/m2-game/src/events.rs:447-491`), or on anything it reads
back from the world. So the table is not a proof that nothing else can:
it lists the inputs that bear on these two contracts.

| Input | Where | Applies to |
|---|---|---|
| Her death (`PlayerDied`) | `mission.rs:4761-4766`, `death.rs:13-16` | both |
| Leaving a watched boundary, 10 s timer | `events.rs:2372`, `events.rs:1016-1027`, `mission.rs:6429-6475` | both; PmcCon018 is known to watch one |
| Getting in or out of a seat (`ObjectInSeat`) | `events.rs:2298-2316` | both; she gets in and out of PmcCon013's helicopter if she boards it |
| An object waking or going to sleep (`ObjectHibernation`), such as a helicopter or target left far behind | `events.rs:2652`, `api.rs:2921`, `crates/m2-game/src/mission.rs:1650` | both |
| Health changes (`ObjectHealth`) | `events.rs:2471`; `mission.rs:4537` (people), `4768` (her) | both |
| An object's death (PmcCon013 has a `CopterDestroyed` function) | wrecked vehicle `mission.rs:7235-7253`; blast, ram or bomb `4708-4713`; knocked loose `4735-4740`; people `4539-4543`; explosives `10070-10079`; broken crates `3081`; mines `mines.rs:81`; bounty pickups `jobs.rs:133`; riders of a wrecked vehicle `crates/m2-game/src/mission.rs:2776`; burst ordnance `crates/m2-game/src/mission.rs:2629`, from `mission.rs:8100`, `9211` | both |
| A script timer (`Event.TimerRelative`) | `events.rs:2176` | both |
| Score short after the two strikes (PmcCon018's script counts 15 s after the second) | script; noted at `autoplay.rs:8147-8150` | PmcCon018 |
| Medevac or the pause menu's Cancel Contract | `mission.rs:2244-2258`, `pause.rs:112` | neither: autoplay does not use them |

Which of these each script uses, apart from what the code's comments
record, cannot be read without the game's data.

## What can stall the bot on them

| Path | Where |
|---|---|
| Leaves a helicopter it is not racing; never winches | `autoplay.rs:1876-1917` |
| Goes back to a marked vehicle it left, so can loop: in, 3 s, out | `autoplay.rs:3171-3217` |
| A ride not reached in 90 s is noted as left (a marked one is still gone back to) | `autoplay.rs:5896-5902` |
| Waits up to 12 s for a new contract's bounds with a strike in hand | `autoplay.rs:1088-1097`, `2425-2441` |
| Goal held at the edge of its bounds; steps back in | `autoplay.rs:1009-1043`, `2144-2174`, `3727-3735` |
| Strikes what the scripts score only with no contract on offer and her weapons away or her goal held | `autoplay.rs:2527-2548`, `8092-8100` |
| A support call turned down is not made again on that target | `autoplay.rs:2007-2016` |
| A scored target with no laser line is given up | `autoplay.rs:5730-5755` |
| Retry or Continue waits for the fanfare to be up | `main.rs:8447-8471` |
| After Continue: offers, then a starter's talk or an HQ door | `main.rs:6709-6768`, `autoplay.rs:3305-3344` |
| Starter's boxes: only `Display` and `Scroll` are answered; a `Numeric` (wager) box would be left up | `mission.rs:12018-12066`, `main.rs:7239-7270` |

## How the runs end

The nightly runner calls a run `stuck` after 600 s of play with no
progress (`crates/m2-nightly/src/detect.rs:175`, `561-572`), and checks
while the run plays, stopping it then (`run.rs:170-182`). Progress is an
objective change, a contract state change, a contract accepted or
completed, or a marker first shown (`detect.rs:323-343`). If that check
is what ended these runs, the last progress was at about 600 s of play in
PmcCon013 (stopped at 20.0 min) and 300 s in PmcCon018 (15.0 min). This
is inferred; the runs' own `stuck` lines give the real start.

The issues drop `stuck` when the quiet stretch began at or after the
cancel, and `not-completed` when anything explains it
(`detect.rs:665-685`). The labels reported for 12-23 include
`not-completed` beside `contract-cancelled`, so they are the run's full
failure list (`run.rs:210`), not the issue kinds, and say nothing about
which came first.

## Ruled out, or not supported

- **The winch as PmcCon018's problem.** Nothing in the repository gives
  it a winch step.
- **The bot leaving PmcCon018's roof early as the only cause of its
  cancel.** The fix for that (#1615) is in `b88da57460`, and #1598's
  latest cancel, at 71.6 s, is from that commit.
- **The static world's regions taken for contract bounds** (the 12-01
  triage on #885 and #890): filtered out since, `mission.rs:6456-6464`.
- **Retry failing.** Neither filed run took Retry. Both contracts are
  challenges, and a wager turns saving off and offers no Retry without a
  starter (`docs/fidelity/contract-flow-and-hvt-capture.md`), so Continue
  is expected. It is common to both but is not shown to be a fault.
- **The stall after the cancel being shared.** Possible: both take
  Continue and must then take the contract again. Nothing in the code
  shows where either one stops.

## Log lines needed

From `run.err` in each nightly folder, `<12-23 night>/PmcCon013` and
`/PmcCon018` (also `20261218-0602Z-gpu0s/PmcCon013` and
`20261218-0602Z-gpu1s/PmcCon018`):

1. `mission: contract cancelled (` and every `mission: cancelled from `
   line after it, including `watcher ...`. This names the script rule.
2. `autoplay: contract cancelled (` and `autoplay: she takes ` (Retry or
   Continue, and whether it says "a wager").
3. Every `autoplay <t> s: on contract` and `objectives` line.
4. Every `accept:` line, above all a box "(Numeric)" or one that "offers
   no contract on offer".
5. The last 200 lines before the run was stopped, for where she stood,
   the run's `stuck` detail ("from N s") and the runner's
   "stopping it (...)" line.
6. PmcCon013: `winch:`, "which she doesn't fly: getting out",
   "is wrecked", `death:`.
7. PmcCon018: "calling in", "support", "laser", "kept within", "outside a
   region", "the scripts wait for", and the scripts' own `print` lines
   near each strike (the score).
