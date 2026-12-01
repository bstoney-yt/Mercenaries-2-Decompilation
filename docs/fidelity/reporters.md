# Reporters: how witnesses report the PMC to their faction

This page covers what the 360 program does when soldiers see the player
wrong their faction. It covers:

- how the infractions are tallied;
- who is picked to report them, and when;
- what the scripts' `Report` library hears.

The faction standing that follows is the scripts' job (`MrxFactionManager`).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01).

The port's versions are `m2-game` `report.rs` (the library) and
`m2-alpha` `mission.rs` (who reports).

## Summary

- Every AI agent keeps a **tally of what it saw the player do**. There are
  seven kinds: `DamagePerson`, `DamageObject`, `DestroyPerson`,
  `DestroyObject`, `Hijack`, `Trespassing` and `SpecialEvent`. Each kind
  has an amount and a count.
- About once a frame, the AI manager **picks at most one reporter per
  faction**. The pick is the agent with the best score: enough
  infractions, near a player, and not busy with an important goal.
- A picked reporter is given a **report goal** aimed at the nearest
  player. The scripts' callback hears it start with state 0, get through
  with state 1, and get stopped with state 2.
- A faction's next reporter waits **120 s** from the start of the last one.

The library's natives are `Report.Init` 0x823405B8, `GetInfractions`
0x823406B8, `SetDelay` 0x82340918, `Completed` 0x82340A20 and `Failed`
0x82340AA0.

## The AI manager's report fields (recovered code)

The AI manager is the object at 0x83458D30 (`*0x831342A8`; set up by
`AiMgr_Init` 0x822F6910).

| Offset | What | 360 default | Set by `Report.Init` |
|---|---|---|---|
| +0x112A4 | 16 reporter slots, 20 bytes each: faction, reporter guid, goal, score, timer | empty | |
| +0x113E4 | slots in use | 0 | |
| +0x113E8 | callback | none | `Callback` |
| +0x113F0 | `SimultaneousReporters` (int) | 1 | yes |
| +0x113F4 | `LossThreshold` | 0.3 | yes |
| +0x113F8 | `GoalPriority` | 3.5 | yes |

The faction manager's script calls `Report.Init { SimultaneousReporters =
1, LossThreshold = 1, GoalPriority = 10 }`, so in play those are the
values.

## The tally (recovered code)

Each agent's tally is at agent +0x1624: seven (amount, count) pairs per
tracked subject. Only one subject is tracked: the list 0x82F13358 (count
0x82F12E14) holds a single entry. `AiMgr_Update` 0x822F8010 fills it from
store 0x83651124 with hash 0x30E4A26F. That is the player's side
(inferred: the scripts call it the PMC).

- `AiInfractions_Add` 0x822D1DB8 adds an amount to one kind and 1 to its
  count.
- `AiInfractions_Total` 0x822D1EA8 sums the amounts of the kinds whose
  count is above 0.
- What agents see. `AiPercept_RecordInfraction` 0x822DEFC0 handles a
  hurtful event the agent perceived. It picks the kind through the jump
  table at 0x822DEF58 and records the infraction. It also changes the
  agent's feeling toward the player. It is called from the perception
  handler 0x822DF388. Which events map to which kind is not traced yet.
- **`Ai.AddInfraction(subject, faction, amount)`**
  (`AiMgr_AddInfractionToWitnesses` 0x822F6FB8; the amount defaults to
  1) works like this:
  - Every agent of that faction (or every agent, for faction 0) whose
    perception record of the subject has a value under 0.5 at +0x8C gets
    the amount as a `SpecialEvent`. (Reading that value as "sees it now"
    is inferred.)
  - Each such agent's feeling drops by the kind's penalty, unless the
    agent's flag 0x17DC bit 0 is set.
  - It returns true whenever a subject was given.

The feeling penalty per kind (`Ai_InfractionFeelingPenalty` 0x822DD4D8)
is multiplied by the faction's multiplier from the table at 0x8363A2D8,
or 1 if the faction has no entry:

| Kind | Penalty |
|---|---|
| `DamagePerson` | 80 |
| `DamageObject` | amount x 80 |
| `DestroyPerson` | 160 |
| `DestroyObject` | 80 |
| `Hijack` | 40 |
| `Trespassing` | 0 |
| `SpecialEvent` | amount x 80 |

`Report.GetInfractions(reporter)` returns the reporter's tally against the
player. Each kind is a pair: the **count first, then the amount**. The
two are packed in that order and handed to the table writer 0x82307FC0.
That this makes them `[1]` and `[2]` is inferred.

## Picking a reporter (recovered code)

`AiMgr_UpdateReporters` 0x822F7158 runs from `AiMgr_Update` each frame,
with the frame time.

**1. Keep the slots up to date.** Each slot's timer counts down. A slot
with a reporter loses it when one of these is true:

- the agent is gone or dead (agent +0x7CC);
- it can no longer report: `Ai_CanReport` 0x822F70E8 wants a record in
  store 0x83657304 without flag 0x100.

When that happens, the callback hears (reporter, **2**), the slot's
reporter and score are cleared, and the agent's report goal is cancelled.
A slot that still has a reporter and a timer above 0 counts as busy. The
free places are `SimultaneousReporters` minus the busy slots.

**2. Find candidates.** This step only runs while a place is free. It
looks at every agent the AI manager knows (0x83458D40, count 0x83459140).
An agent qualifies when all of these hold:

- it is alive;
- it is not already reporting (flag 0x17DC bit 3 clear);
- flag 0x17DC bit 0 is clear;
- flag 0x1367 bit 7 is set (what this flag means is not traced);
- **some player is within 60 m** on the ground plane and **within 20 m**
  in height. If that player's state bits (entry +0x464, bits 27-30) equal
  3, the range is **90 m** and height doesn't count. What that state is,
  is not traced;
- its current goal's priority is **under `GoalPriority`**;
- its tally total against the player is **over `LossThreshold`**, and
  `Ai_CanReport` passes.

Each candidate gets a **score of total / (priority² + 16) x 16**, where
priority is its current goal's priority. Each faction has one slot (keyed
by agent +0x17E0):

- If the faction has no slot and fewer than 16 are in use, a slot is made
  for this candidate.
- If the faction already has a slot, the candidate takes it only when the
  slot's timer has run out and the candidate scores higher than the
  reporter it holds.

**3. Start the reports.** For each slot whose timer has run out and that
has a candidate, while a place is free:

- If the candidate's total is no longer above 0, the slot is cleared.
- Otherwise the target is the first player within **1000 m**.
  - Normally, the agent is given goal kind **0x25** (the report goal) with
    that player as its target. The goal's priority is `GoalPriority`.
  - If the agent's byte 0xC6C is set, no goal is given. Instead the agent
    is marked as reporting (flag 8), its 0x17EC is set to **30 s**, and
    the callback hears (reporter, 1) at once. What that byte is, is not
    traced.
- The slot's timer is set to **120 s**, and the callback hears
  (reporter, **0**).

**Getting through.** The agent state that the report goal runs has
begin and end methods. These are in the table at 0x82B78018, entry 0xC:

- `AiState_Report_Begin` 0x822C5078 calls back (reporter, **1**). The
  faction manager then starts its 10 s HUD timer.
- `AiState_Report_End` 0x822C5110 calls back (reporter, **2**) unless
  the report finished.

How the goal gets the agent to that state is not traced (for example,
moving toward the player, or reaching a radio).

**The end.** `Report.Completed(reporter)` and `Report.Failed(reporter)`
both go to `AiMgr_EndReport` 0x822F6E18:

- The reporter's slot is freed.
- A reporter that hadn't got through has its report goal cancelled.
- On **Completed**, the tally of **every agent of that faction** is
  cleared. So the same deeds are not reported twice.
- The slot's 120 s timer keeps running. The faction can't get a new
  reporter before then.

`Report.SetDelay(reporter, seconds)` sets that reporter's slot timer.
Its default is 15 s.

## The port today

| What | 360 | Rust |
|---|---|---|
| Who reports | the best-scoring agent of the faction within 60 m of a player (20 m in height), with a goal priority under 10 and a tally over 1 | the nearest live member of the faction within 80 m of the deed, not the victim (`REPORT_WITNESS`, invented) |
| When | in the frame the tally passes the threshold, one slot per faction, at most `SimultaneousReporters` at once | as the infraction happens |
| Between reports by one faction | 120 s from the start of the last report | none |
| Getting through | when the report goal's agent state begins (state 1) | after 4 s (`REPORT_CALL_IN`, invented) |
| Giving up | when the reporter dies or can't report (state 2) | after 30 s (`REPORT_GIVE_UP`, invented) |
| After `Report.Completed` | the whole faction's tallies are cleared | the reporter's own tally is taken |
| `Report.SetDelay` | sets the slot's timer | ignored |
| `Ai.AddInfraction` | `SpecialEvent` for every agent of the faction that sees the subject, plus a feeling penalty | a command to the game (`api.rs`), same arguments |

To port it:

1. Keep the per-agent tally.
2. Run the three steps above each frame, with the 120 s slot timer.
3. Call back 0, then 1 when the reporter's report state begins, and 2 if
   it is lost.

The movement the report goal makes is still open. Until it is traced, a
fixed wait before state 1 stays invented.

## Still open

- What the report goal 0x25 does (does the reporter move, and where?) and
  what ends it.
- The jump table 0x822DEF58: which witnessed events count as which kind,
  and with what amount.
- The meaning of agent flag 0x1367 bit 7, byte 0xC6C, and the player
  state bits that allow 90 m.
- Whether `GetInfractions` really puts the count in `[1]` and the amount
  in `[2]`. If so, `report.rs`'s "{ _, count }" reading is reversed.
