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
  hurtful event the agent perceived. It is called from the perception
  handler 0x822DF388. It also changes the agent's feeling toward the
  attacker. It records an infraction only when:
  - the victim belongs to the agent's own faction (or is the agent);
  - the attacker's faction is a different one;
  - the amount is over 0.01.

  The amount is the event's own amount (at least 0.1). It is multiplied
  by the victim's value from store 0x83653DC4 when the victim has one.
  For a victim without one, a check (0x822F0DE0) can make the event count
  only for event 1, and then at x 0.2.

  The jump table 0x822DEF58 picks the kind from the event and from whether
  the victim is a person:

  | Event | Person | Object |
  |---|---|---|
  | 0 | `DamagePerson` | `DamageObject` |
  | 1 | `DestroyPerson` | `DestroyObject` |
  | 2, 3 | `Hijack` | `Hijack` |
  | 4 | `Trespassing` | `Trespassing` |
  | 5 and up | `SpecialEvent` | `SpecialEvent` |

  Which stimuli the perception handler 0x822DF388 sends as each event
  (traced; 0x822DEFC0 has no other caller):

  | Stimulus (kind, `& 0x1F8`) | Event | Amount | Attacker, victim |
  |---|---|---|---|
  | Physics contact (35, 0x20) | 0 | contact size x 0.01, at most 1; a person's type-3 contact is size 100, so 1 | +0x38 (0x822F1FB0), +0x44 |
  | Object death (43, 0x28; death queue 0x831B21C0) | 1 | 1 | the killer (+0x38), the dead object (+0x44) |
  | Rider event (59, 0x38; `Stimulus_FromRiderEvent`) | 2, or 3 with flag 0x8000000 | 1 | the rider (+0x44), the vehicle (+0x48) |

  Nothing sends event 4 (`Trespassing`). A round's impact (kind 11) is
  handled without 0x822DEFC0, so a hit that doesn't kill is no deed.

  The victim value store 0x83653DC4 is the `FactionValue` component
  (header 0x83653DAC). The data holds 164 records, all 1, on buildings
  and vehicles; no person has one. The check 0x822F0DE0 is about a victim
  whose percept is a vehicle-like kind (bits 0x1E of 4 or 0xC) with no
  rider (+0x48 = 0): only its destruction counts, at x 0.2.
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
player, keyed by kind name. Each value is `{ count, amount }`. The
writer 0x82307FC0 pushes the count and then the amount, and 0x82309A70
stores the top value at `[2]` and the one below it at `[1]`. So the faction
manager, which reads the second value, docks standing by the **amount**
(the summed, weighted event amounts), not by the count.
`GetInfractions` (0x823406B8) reads the tally's first slot as it is, in
the order `DamagePerson`, `DamageObject`, `DestroyPerson`,
`DestroyObject`, `Hijack`, `Trespassing`, `SpecialEvent` (+0x1624 on,
8 bytes each). `Ai.SetInfractionMultiplier` (0x823138B8) fills the table
0x8363A2D8, which only the feeling penalty reads: it does not scale
what `GetInfractions` answers.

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

**Getting through.** Goal 0x25 is the goal named **`report`**: index 37
of the goal-name table at 0x82B77E38, which runs from `none`, `aquire`
and `follow` to `exercise`. It is carried out by agent action state 0xC.
The action-state table at 0x82B77F18 has 20-byte entries: id, 0, begin,
end, update. State 0xC works like this:

- **Begin** (`AiState_Report_Begin` 0x822C5078) records the target's
  position, sets the "reported" flag (0x80000) and calls back (reporter,
  **1**) at once. The faction manager then starts its 10 s HUD timer.
- **Update** (0x822C51A8) turns the agent toward the target and plays the
  call-in animation (hash 0x7F124A6E). When that animation is done, it
  drops back to the idle state. The agent doesn't walk anywhere.
- **End** (`AiState_Report_End` 0x822C5110) calls back (reporter, **2**)
  only if begin never set the flag.

So state 1 comes as soon as the planner starts the report action, which
is the planner pass after the goal is given (inferred: the planner pass
itself was not read). There is no travel and no fixed wait. An agent
with byte 0xC6C set gets no goal and hears state 1 in the same frame.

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
| Who reports | the best-scoring agent of the faction within 60 m of a player (20 m in height), with a goal priority under 10 and a tally over 1 | the same (`m2-engine` `reporters.rs`), by each agent's own tally (`infractions.rs`); the 90 m case not read |
| What an agent tallies | the deeds it perceives (table above) | people: her vehicle's hits (event 0, 50 m) and those she killed (event 1, 40 m); vehicles: wrecked after her hurt (event 1, 40 m), met by her car (event 0 at the contact's amount, its heard radius), taken by her to drive (event 2, 50 m: inferred from the rider message's 50, a friendly witness over +33 lets it go, inferred band); the scripts' target buildings she brings down (event 1); by `FactionValue`, an empty vehicle without one only wrecked at x 0.2 (ridden: its template seats a crew, inferred); `Ai.AddInfraction` adds `SpecialEvent`s. Inferred: perceiving is taken as being within the heard radius |
| When | in the frame the tally passes the threshold, one slot per faction, at most `SimultaneousReporters` at once | the same |
| Between reports by one faction | 120 s from the start of the last report | the same |
| Getting through | as soon as the report action starts: no travel, the reporter faces her and plays the call-in animation (state 1) | the next tick (no turn or call-in clip yet) |
| Giving up | when the reporter dies or can't report (state 2) | when he dies (the can-report store is not read) |
| After `Report.Completed` | the whole faction's tallies are cleared | the same |
| `Report.SetDelay` | sets the slot's timer | the same (default 15 s) |
| `GetInfractions` values | `{ count, amount }` of the reporter's tally | the same, his tally as it stands |
| `Ai.AddInfraction` | `SpecialEvent` for every agent of the faction that sees the subject, plus a feeling penalty | the same (`npc.rs` `add_infraction`) |

## Still open

- Whether the minds' own perception of the contact, death and rider
  stimuli narrows them further than the heard radius (the port takes
  every member of the faction within it).
- Buildings other than the scripts' targets: the port's destruction
  (`destruct.rs`) doesn't say whose blast or round brought one down.
- Event 3 (the rider event's flag 0x8000000): what sets it is not read;
  the port sends event 2 (both are `Hijack`).
- The meaning of agent flag 0x1367 bit 7, byte 0xC6C, and the player
  state bits that allow 90 m.
