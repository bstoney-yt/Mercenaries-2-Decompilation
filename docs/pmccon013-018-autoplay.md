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

## Shown: the autoplay cannot complete PmcCon013

The contract asks her to lift a load with a helicopter's winch and set it
down (`crates/m2-alpha/src/winch_check.rs:1-14`).

- The winch answers only `intent.trigger.next_explosive`
  (`crates/m2-alpha/src/game.rs:2089-2096`).
- The autoplay sets that in one place, on foot, to take up C4
  (`crates/m2-alpha/src/autoplay.rs:5190-5197`).
- In a helicopter with no race on, it gets out after 3 s and does not take
  that one again (`autoplay.rs:1876-1917`).
- The autoplay's ride search also skips helicopters
  (`autoplay.rs:3509-3512`).

Test: `a_helicopter_that_is_not_racing_is_left_with_its_winch_unused`
(`autoplay.rs`), headless.

So PmcCon013 cannot complete in a nightly run whatever else is fixed.
Closing this needs a new autoplay behaviour (fly to the load, winch it,
set it on a stack and hold still). That is a feature, all of it invented
bot tuning, and it can only be checked in play; it was not attempted.
This does **not** explain the cancel.

## Every path that can cancel

The only thing that cancels is the scripts calling `Pg.ContractCancelled`
(`crates/m2-game/src/api.rs:6873-6883`). It is counted and its Lua stack
logged at `crates/m2-alpha/src/mission.rs:5361-5372`; the autoplay
answers the fanfare at `crates/m2-alpha/src/main.rs:8431-8471`. What the
port feeds the scripts that they can cancel on:

| Input | Where | Applies to |
|---|---|---|
| Her death (`PlayerDied`) | `mission.rs:4761-4766`, `death.rs:13-16` | both |
| Leaving a watched boundary, 10 s timer | `events.rs:2372`, `events.rs:1016-1027`, `mission.rs:6429-6475` | both; PmcCon018 is known to watch one |
| An object's death (PmcCon013 has a `CopterDestroyed` function) | wrecked vehicle `mission.rs:7235-7253`; blast, ram or bomb `mission.rs:4708-4713`; knocked loose `mission.rs:4735-4740`; people `mission.rs:4539-4543`; explosives `mission.rs:10070-10079` | both |
| A script timer (`Event.TimerRelative`) | `events.rs:2176` | both |
| Score short after the two strikes (PmcCon018's script counts 15 s after the second) | script; noted at `autoplay.rs:8147-8150` | PmcCon018 |
| Medevac or the pause menu's Cancel Contract | `mission.rs:2244-2258`, `pause.rs:112` | neither: autoplay does not use them |

Which of these each script uses, apart from what the code's comments
record, cannot be read without the game's data.

## Every path that can stall the bot on them

| Path | Where |
|---|---|
| Leaves a helicopter it is not racing; never winches | `autoplay.rs:1876-1917` |
| Waits up to 12 s for a new contract's bounds with a strike in hand | `autoplay.rs:1088-1097`, `2425-2441` |
| Goal held at the edge of its bounds; steps back in | `autoplay.rs:1009-1043`, `2144-2174`, `3727-3735` |
| Strikes what the scripts score only with no contract on offer and her weapons away or her goal held | `autoplay.rs:2527-2548`, `8092-8100` |
| A support call turned down is not made again on that target | `autoplay.rs:2007-2016` |
| A scored target with no laser line is given up | `autoplay.rs:5730-5755` |
| Retry or Continue waits for the fanfare to be up | `main.rs:8447-8471` |
| After Continue: offers, then a starter's talk or an HQ door | `main.rs:6709-6768`, `autoplay.rs:3305-3344` |
| Starter's boxes: only `Display` and `Scroll` are answered; a `Numeric` (wager) box would be left up | `mission.rs:12018-12066`, `main.rs:7239-7270` |

## Ruled out, or not supported

- **The winch as PmcCon018's problem.** It has no winch step.
- **The bot leaving PmcCon018's roof early as the only cause of its
  cancel.** The fix for that (#1615) is in `b88da57460`, and #1598's
  latest cancel, at 71.6 s, is from that commit.
- **The static world's regions taken for contract bounds** (the 12-01
  triage on #885 and #890): filtered out since, `mission.rs:6456-6464`.
- **Retry failing.** Neither run took Retry. Both contracts are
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
5. The last 200 lines before the run was stopped, for where she stood.
6. PmcCon013: `winch:`, "which she doesn't fly: getting out",
   "is wrecked", `death:`.
7. PmcCon018: "calling in", "support", "laser", "kept within", "outside a
   region", "the scripts wait for", and the scripts' own `print` lines
   near each strike (the score).
