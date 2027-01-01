# AI minds: how a person's AI turns what it senses into goals

This page covers the 360's AI from what a mind perceives to what it
plans:

- how the AI manager steps every mind under a time budget;
- what one mind update does, in order;
- the ten percept handlers that rate what a mind knows of;
- the goal list: how goals are posted, ranked, decayed and dropped;
- the goals each handler posts, with their priorities.

The world's side (what offers itself to be seen and heard) is in
[stimuli.md](stimuli.md). Work already in the port is not repeated:

- target choice is in `m2-engine` `ai_target.rs`;
- sensing records are in `ai_sense.rs`;
- the planner is in `ai_plan.rs`, and its runtime in [ai-planner.md](ai-planner.md);
- the alarm goal is in `alarm_goal.rs`;
- the anchor is in `ai_anchor.rs`;
- the report goal is in [reporters.md](reporters.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tags `minds-2026-12-01` and `calls-2026-12-01`).

## Summary

- **Budget.** The AI manager steps every mind each frame within a time
  budget. Minds past the budget skip sensing and thinking that frame. Their
  time carries over to the next frame.
- **Ten handlers.** A mind rates each thing it knows of through up to ten
  handlers, chosen by a mask: 0x3FF on foot, 0x39 in a vehicle.
- **Goals.** A goal is a kind, a target, a priority and a decay. A mind
  holds at most **four**.
  - At each update, every priority is multiplied by its decay. A goal that
    falls under 0.0001 is dropped.
  - A newcomer must beat a held goal by **5 percent** to rank above it.
    Ranking uses the same margin.
- **Idle.** An idle goal at priority **0.05 to 0.1** is always there, so a
  mind with nothing to do idles.
- **Priorities.** The handlers post goals at about **9 to 10**: attack 9,
  get in 9.5, drive 9.6, raise the alarm 9.9. Scripts post at 3 (`medPri`)
  or 14 (`hiPri`), so a script's high priority beats anything a mind
  thinks of.
- **Interest by distance.** Heard events are rated `a / (d² + b)`, with a
  and b by kind: impacts 32/16, gunshots 200/100, crashes 16/16. So a shot
  at 10 m rates 1.0 and an impact at 2 m rates 1.6: the near impact matters
  more (the shot is 0.625 of it). A shot rates 2.0 at point blank and 0.4
  at 20 m.

## The AI manager's loop

`Ai_UpdateMinds` (0x822F8270, from 0x822F7E28): **Traced**, except the
units.

- Minds are kept in a list (0x83458D40, count at 0x83459140). They are
  stepped from the last to the first.
- Each mind gets `Mind_Update` with a set of flags:
  - bit 1: sense;
  - bit 2: think.
- The time spent so far is read from the AI's timer (0x822FB0E0 on
  0x83458D30). The budget is **4** (0x82B77D98).
  - When at least a tenth of the budget is used, and the time spent plus
    the minds left times the average cost per mind passes the budget, the
    next minds lose their low four flag bits.
  - Once the budget itself is passed, later minds get no flags at all.
- A mind keeps its own clock (+0x1160): this frame's `dt` is added to it.
  It goes back to 0 only when the mind ran with flags. A skipped mind
  catches up on its next full update.
- The average cost per mind (0x8345CA20) follows each frame's measured
  cost through a smoothing step.

The timer is the CPU clock since the frame's AI began, times 1000, over
the clock's rate, capped at 50: **milliseconds**. So the AI may take
**4 ms** of a frame. **Traced.**

The loop also runs three one-shot gates. Each sets a bit in 0x831342B0
once its time passes: bit 1 at **13 s**, bit 2 at **5 s**, bit 4 at
**7 s**. Bit 1 lets minds whose goal is `idle`, `patrol` or
`walkthesidewalks` call 0x822F9830 from where they stand. **Open:** what
0x822F9830 does, and what reads the other two bits.

## One mind's update

`Mind_Update` (0x822D9C10): **Traced**, in this order.

1. **Sense** (flag bit 1):
   - the clock is added to the sense timer (+0xC40);
   - the glance list (+0x167C) is cleared;
   - `Mind_UpdatePercepts` walks everything the mind knows of (see below);
   - glances are merged;
   - 0x822E2000, 0x822DADA0, 0x822D8890 and 0x822DDA20 run (**Open**:
     what each does).
2. **Goals.** `Goals_PostIdle` posts the idle goal for the mind's mode.
3. **Think** (flag bit 2):
   - `Mind_Leash` keeps the mind near home;
   - the mind's look target is chosen (0x822D67B0);
   - 0x822D9688 runs.
4. **Plan.** `Mind_Plan` (0x822D90D8): when the top goal changed, its GOAP
   target state is built (`Goal_ToWorldState`) and the planner runs
   (already ported, `ai_plan.rs`).
5. **Decay.** `Goals_DecayAndSort` (0x822CFCB0) runs. If no idle goal is
   left, it is posted again.
6. **Heat** (+0x1730, already ported):
   - +1 for each update with a target;
   - -0.5 for each update without one (unless the goal is `investigate`);
   - kept within 0 to 500.

   While heat is above 0, the mind's alert multiplier (+0x804) is
   **1.5**. Otherwise it is 1.0.
7. **Crowding.** The mind's +0x808 is set to `1 - 4900 / (n² + 4900)`,
   where n is the number of things it knows of. **Open:** who reads it.

## What a mind knows: percepts

A mind keeps one **percept** for each thing it knows of. A percept is a
copy of the thing's stimulus header (flags, position, velocity, facing,
ids; `Percept_CopyFromStimulus` 0x822D5118), plus the mind's own view of
it. Percepts are found by id in a map of 128 slots at +0x820
(`PerceptMap_Find` 0x822D6300).

`Mind_GetOrAddPercept` (0x822DBD60) gives a mind its percept of an id. If
it has none, one is made from the world's stimulus. A percept made from an
object, rather than an event, is kept at least **300 s**. A caller may
raise how long a percept is kept: 1 s is common, 0.5 s for a rider, 0.6 s
for a heard event. **Traced.**

| Offset | What | Evidence |
|---|---|---|
| +0x0..+0x4C | Copied from the stimulus (see [stimuli.md](stimuli.md)) | Traced |
| +0x5C | Distance from the mind, m | Inferred (from its uses) |
| +0x64 | Keep for at least, s | Traced |
| +0x8C | Age, s | Traced |
| +0x90 | Handled again at this age | Traced |
| +0x98 | Time to the next handling; 999.9 means "not until reset" | Traced |
| +0xA0 | The attitude it should drift toward | Traced |
| +0xC4 | Interest (the handlers' score) | Traced |
| +0xE4 | Attitude, -100 to 100 | Traced |

**Attitude bands.** Below **-33** is hostile, above **+33** is friendly,
and in between is neutral. `Percept_SetFeeling` (0x822D5BF8) posts a
message when a percept's attitude crosses a band. `Percept_GetFeeling`
(0x822CED18) reads it, capped at **-38** while the hostile flag is set.
`Ai.SetFeeling` reaches it through `Mind_SetFeelingToward` (0x822F9438).
`Attitude_FlagsFor` (0x82163CE0) turns an attitude into what the mind may
do, through a step table:

- bit 2: may attack (already ported);
- bit 4: may scan toward it;
- bit 8: reacts to its signals;
- bit 0x20: counts it as a person seen.

**Traced.**

`Mind_UpdatePercepts` (0x822DDF50), for each percept whose handling timer
is at 0: **Traced.**

1. Its record is refreshed from the world (0x822D5468). Its attitude
   drifts toward the faction relation (0x822D57A8).
2. A visibility value (+0xAC) is set to 1 while the thing is in sight.
   Out of sight, it fades at `dt / 15` per second.
3. If the mind's mask allows, each enabled handler (table 0x82B77DE8, one
   bit per entry) rates the percept.
4. Its threat is added, by direction, to the mind's danger fields (within
   **40 m**, `Mind_AddDanger` 0x822DDCF8).
5. Two timers count down: +0xC0 to 0, and +0xD0 within 0 to 5 s.

## The ten handlers

The handler table is at 0x82B77DE8. Entry n answers to mask bit `1 << n`.

| Entry (bit) | Function | What it does |
|---|---|---|
| 0 (0x1) | `PerceptHandler_VehicleEntry` 0x822DE380 | A vehicle-entry event links the rider to the vehicle. The rider's percept takes the vehicle's attitude. Handled again after 2 s |
| 1 (0x2) | `PerceptHandler_Threat` 0x822E0988 | The attack score (already ported in `ai_target.rs`) |
| 2 (0x4) | `PerceptHandler_Events` 0x822DE528 | Signals from other AI (see below) |
| 3 (0x8) | `PerceptHandler_Sounds` 0x822DF388 | Heard events (see below) |
| 4 (0x10) | `PerceptHandler_Vehicles` 0x822DF988 | A vehicle takes its driver's attitude. On foot: step aside. In a vehicle: horn. A vehicle a player drives: wears down its disguise and remarks on it ([note](gaps/disguise-watchers-and-lines.md)) |
| 5 (0x20) | `PerceptHandler_DodgeVehicle` 0x822E02A0 | Dive from a vehicle on a collision course |
| 6 (0x40) | `PerceptHandler_Kind10` 0x822E07A0 | Interest in a fast object by its speed |
| 7 (0x80) | `PerceptHandler_Targets` 0x822E0D68 | Target bookkeeping, scanning, getting in a vehicle to chase |
| 8 (0x100) | `PerceptHandler_FireLines` 0x822E1CE0 | Lines of fire: keeps the 16 nearest people flagged 0x8000000 (see below) |
| 9 (0x200) | `PerceptHandler_Alarm` 0x822E1DD0 | Raise an alarm (already ported in `alarm_goal.rs`) |

On foot, all ten run (0x3FF). In a vehicle, only entries 0, 3, 4 and 5
run (0x39, 0x822D7D50). **Traced.**

### Heard events (entry 3)

`PerceptHandler_Sounds` (0x822DF388) rates point events of the sound
family (flags & 7 = 3) by kind. d is the event's distance (+0x5C).
**Traced.**

| Kind | Interest | Also | Handled again after |
|---|---|---|---|
| 11 (impact) | `32 / (d² + 16)`, unless the mind is one of the round's own | Fresher than 0.25 s: posts the reaction message `impact` (hash 0xA9FC5F87) at priority 200 | 0.6 s |
| 19 (gunshot) | `200 / (d² + 100)` | Fresher than 0.25 s: posts `impact` at priority 50 for the shooter. A player's shot drops the disguise of the players riding with them (0x824457F8, through the link table 0x83656008) | 1 s |
| 27 | `400 / (d² + 400)` | | 5 s |
| 35 (crash) | `16 / (d² + 16)`, times `0.1 + 0.01 x attitude` for others' crashes | The mind turns toward it (0x822DEFC0) | 1 s |
| 43 (object event) | `192 / (d² + 256)` on foot | The mind looks toward it (0x822DAFD0) | 4 s |
| 59 (rider event) | | The rider and vehicle are linked (0x822DEFC0, mode 2 or 3) | |

**Inferred:** the hash 0xA9FC5F87 is the FNV-1a hash of "impact".

### Signals from other AI (entry 2)

`PerceptHandler_Events` (0x822DE528) rates point events of a second family
(flags & 1 = 1 and flags & 6 = 4), by the sub-kind in bits 3..6. These
events ask the minds that sense them to do something.

| Sub-kind (flags & 0x78) | Response | Evidence |
|---|---|---|
| 0x08 | Goal `moveto` (0x20), priority 9 | Traced |
| 0x18 | Sighting call: the hearer's percept of the one it names is made if need be and counts as in sight for 0.9 s (+0x64 = 0.9; 0x822DDF50 holds its visibility at full while +0x64 > 0). Sent by 0x822D8890 (timer 0, 0.8) with the target in sight. **Ported** (`SenseTable::tell_seen`) | Traced |
| 0x20 | Goal `attack` (0x15), priority 9, decay 0.99 | Traced |
| 0x28 | Chatter line 0x2E0D7E3F at 50 m (event kind 45) | Traced |
| 0x30 | Goal `takecover` (0x16), priority 8, decay 0.98; interest `300 / (d² + 400)` | Traced |
| 0x40 | Everyone out: a mind in the named vehicle takes goal `exit` (0x1D), priority 9.9999 | Traced |
| 0x48 | Interest `75 / (d² + 100)` | Traced |
| 0x50 | Goal `enter` (0x1C) the named vehicle, priority `7 x 400 / (d² + 400)`, decay 0.98. Within 20 m only | Traced |
| 0x58 | The caller's percept is marked as heard calling (+0xD0 = 5 s) | Traced |
| 0x60, 0x68 | Answers: the hearer says chatter line 0x5BB12A5A (about the one the caller's line named) or 0xDC7060F2 at 50 m, through `Chatter_Post` (0x822D2920 is its wrapper, not an AI message). Both are chatter event kinds (table 0x831334F8, kinds 43 and 11, priority 1). Sent when a line posted with mode 2 or 3 has been played: 0x60 for 0x939E5ED5 and `Spot`, 0x68 for the closing-in callout 0xBF0C1F5D (posted with mode 2). **Ported** (`mind_timers::answer`, lines from the speaker's chatter table: `chatter_lines`) | Traced |

Each handled signal is handled again after **3 s**.

**Who sends them.** A signal's kind is `sub-kind | 5`. **Traced.**

- **An AI's call** (`Mind_Shout` 0x822D71A0, through `Ai_MakeCall`
  0x822D4E98). It is placed 1.5 m above the caller. It is heard within
  `40 x loudness` m and seen within 1.2 times that. Each call type has its
  own slot: after a call, the slot waits for its stored pause, and the next
  pause is **8 to 10 s**. An attacking mind (goal `attack`) calls sub-kind
  0x58 at loudness 0.7 (heard within 28 m). Other calls come from 0x822DAA18,
  0x822C95D8 and 0x822D8890. **Open:** which sub-kinds those send.
- **`Ai.EveryoneOut(vehicle[, at])`** (0x82312340): sub-kind 0x40, heard
  within 25 m, naming the vehicle.
- **The player's character update** (0x8242E7A0):
  - sub-kind 0x40, heard within 30 m and seen within 40 m, naming the
    player's vehicle, on one of the player's actions;
  - sub-kind 0x50, heard within 30 m and seen within 40 m, naming the
    vehicle, when the player's disguise in it is dropped. Soldiers within
    20 m then go to get in it.

  **Open:** which player actions these are.

### Lines of fire (entry 8)

`PerceptHandler_FireLines` (0x822E1CE0). For each person percept
(kind bits 2) flagged **0x8000000**, it keeps the nearest **16** in a list
(+0x14E8, count +0x1528, cleared at each sense pass). When the list is
full, the farthest one is replaced by a nearer one. `Mind_BuildFireLines` (0x822BF040, from the
movers 0x822BED80 and 0x822BEA78) turns each into a segment: from the
person to **3 m** along their facing. **Traced.**

**Inferred:** these are other people's lines of fire, which the mover
keeps out of. **Open:** what sets 0x8000000 on a stimulus.

### Vehicles (entries 4 and 5)

- **Step aside** (entry 4, 0x822DF988). This is for a mind on foot, from a
  vehicle under 10 m away, or on a course to pass within **2 m** (**6 m**
  if the mind is hostile to it, attitude below -33) of the mind. Times 1.2
  as a margin, within the next **3 s**. The mind adds a sidestep
  (`Mind_AddSidestep` 0x822C05B0): urgency 9.8 when under 10 m, else
  `7 x (1 - 25 / (v² + 25))`. **Traced.**
- **Horn** (entry 4). A mind driving, blocked by a person within 40 m,
  posts message 0xC1FC72DA at 200. **Traced** (the message);
  **Inferred** (that it is the horn).
- **Dive** (entry 5, 0x822E02A0). A vehicle whose path over the next
  seconds passes the mind within its half-width + 1.2 m:
  - if it is under 4 m away, the mind may (a random roll) take goal
    `react` (0x24) with the dive action 0x502CD7E4, priority **9**;
  - if it is farther, priority **4.5**;
  - otherwise the mind sidesteps.

  The vehicle's interest is `3 / (d + 3)`. **Traced.**

### Targets and chases (entry 7)

`PerceptHandler_Targets` (0x822E0D68): **Traced.**

- It keeps the mind's current target (+0x1454) valid. It drops the target
  when the mind may no longer attack it, or when it is a vehicle with no
  one hostile in it.
- **Scan.** When the mind may scan a thing it cannot attack, it takes goal
  `aimedscan` (0x23) toward its position, at most once every **10 s**.
  The priority is `500 / (d² + 2500) + 0.2`.
- **Chase.** When the target is in a vehicle and the mind is on foot:
  - a usable vehicle (under 40 m, upright, not reserved, over half
    health) gives goal `drive` (0x12), priority **9.6**, decay 0.995;
  - else goal `enter` (0x1C), priority **9.5**, decay 0.98, for the seat
    (driver, or seat 6).

  A mind claims the vehicle with a score of `40 - distance` (doubled when
  it is on foot). A vehicle in line with the target (within about 15°) is
  not chosen.

## The goal list

A goal is 0x38 bytes. **Traced.**

| Offset | What |
|---|---|
| +0x0 | Kind (index into the goal names at 0x82B77E38) |
| +0x4 | Target id |
| +0x8 | Priority |
| +0xC | Decay, per update |
| +0x10..+0x18 | Position (-1, 9e9, -1 when none) |
| +0x1C..+0x30 | Kind-specific values (an action hash, a seat, a second id) |
| +0x34 | From a script |
| +0x35 | Started |

The goal kinds handled here, by name: `follow` 2, `flee_from_pos` 5,
`pathmove` 7, `go_home` 8, `patrol` 0xB, `walkthesidewalks` 0xD, `idle`
0x11, `drive` 0x12, `attack` 0x15, `takecover` 0x16, `investigate` 0x17,
`triggeralarm` 0x18, `move_within_boundary` 0x19, `enter` 0x1C, `exit`
0x1D, `change_feeling` 0x1F, `moveto` 0x20, `aimedscan` 0x23, `react`
0x24, `report` 0x25.

**Posting** (`Goals_Post` 0x822D0258): **Traced.**

- While the mind is held to its anchor (`ai_anchor.rs`), the movement
  goals are refused: `follow`, `flee_from_pos`, `pathmove`, `go_home`,
  `patrol`, `walkthesidewalks`, `drive`, `takecover`,
  `move_within_boundary`, `moveto`.
- A script's goal goes to a queue of **16** (`Goals_QueueScripted`
  0x822CEF18). The script's goal wins over the mind's own while its
  priority is at least the mind's top goal's (`Goals_ScriptedWins`
  0x822B1780).
- Others are inserted (`Goals_Insert` 0x822CF7C0):
  - A goal of the same kind and target replaces the one held, in place.
    So do `investigate` and `aimedscan` of any target.
  - An `investigate` within **10 m** of one already done is ignored.
  - Otherwise it goes in front of the first goal it beats by 5 percent
    (priority > held x 1.05).
  - With four goals already held and none beaten, it is dropped.

**Each update** (`Goals_DecayAndSort` 0x822CFCB0): **Traced.**

- Every priority is multiplied by its decay. A decay of 1 never fades. A
  decay of 0.98 halves a goal in about 34 updates.
- A goal under 0.0001 is dropped.
- The list is re-sorted: a goal moves up only past one it beats by 5
  percent.
- When the top goal changes, the mind replans.

**Note:** the decay is per update, not per second. A mind skipped by the
budget does not decay its goals that frame. **Traced.**

**The idle goal** (`Goals_MakeIdle` 0x822D0FA8, `Goals_PostIdle`
0x822D03D8): **Traced.**

- The idle goal is `idle` (0x11) at the mind's home point, priority
  **0.05**, decay 1. It is re-posted at **0.1** when missing.
- A mind whose leader is in a vehicle it can use takes
  `walkthesidewalks` (0xD) at **2.5** instead.
- Modes 1 to 4 (+0x730) have their own idle behaviours (0x822D12A8,
  0x822D11D8, 0x822D1798, 0x822D18B0).
- Mode 1 (`Goals_FollowMode`) follows a leader:
  - a leader who is too far, dead or hostile ends it, with the script
    messages `targettoofar`, `targetdead` and `targethostile`;
  - a vehicle it cannot get in ends it with `cantenter`;
  - beyond the outer radius, the goal is `moveto` (0x20). Its priority is
    scaled down near the radius by
    `1 - k / (d² + k)`, where `k = (outer - inner)² / 4`;
  - when the leader leaves a vehicle, the goal is `exit` (0x1D).

**The leash** (`Mind_Leash` 0x822D7498): when the mind is beyond its
home radius, it takes `moveto` home at priority **0.8**, decay 0.999.
**Traced.**

## Port today

- **Ported:**
  - target choice (`ai_target.rs`: entry 1, attitude, heat);
  - sensing records (`ai_sense.rs`);
  - the planner and the goal-to-state step (`ai_plan.rs`);
  - the alarm goal (`alarm_goal.rs`: entry 9);
  - the anchor (`ai_anchor.rs`).
- **Not ported:**
  - the manager's time budget (the port steps every mind fully);
  - the goal list with priorities, decay, the 5 percent margin and four
    slots;
  - the idle goal;
  - the scripted goal queue's precedence;
  - handlers 0 and 2 to 7: interest by distance for heard events, signals
    between AI, step aside, dive, scan and chase.

## Port checklist

1. **A goal list per mind.** It holds at most 4 goals of
   {kind, target, priority, decay, position}:
   - insert where the goal beats a held one by 5 percent, replace a goal
     of the same kind and target, and drop the goal when the list is
     full;
   - each update, multiply each priority by its decay and drop goals under
     0.0001;
   - re-sort with the 5 percent margin;
   - replan when the top goal changes.
2. **The idle goal.** Post `idle` at 0.05 (0.1 when re-posted), so the
   list is never empty.
3. **Scripted goals.** A script's goal wins while its priority is at least
   the top goal's (medPri 3, hiPri 14).
4. **Refusals.** While the mind is anchored, refuse the ten movement
   kinds listed above.
5. **Heard events.** Interest by kind: impacts `32/(d²+16)`, shots
   `200/(d²+100)`, crashes `16/(d²+16)`, object events `192/(d²+256)`.
   Handle each again after 0.6, 1, 1 and 4 s.
6. **Vehicles.**
   - Step aside from a vehicle passing within 2 m (6 m if hostile) × 1.2
     in the next 3 s, or under 10 m away.
   - Dive (`react`, 9) under 4 m.
7. **Chase.** When the target drives off: `drive` (9.6, 0.995) with a
   usable vehicle under 40 m, else `enter` (9.5, 0.98).
8. **Scan.** `aimedscan` at `500/(d²+2500)+0.2`, once per 10 s.
9. **Budget.** Step minds under a per-frame budget. Skipped minds keep
   their `dt`.
10. **Measure before and after.** In a fixed scene, log each soldier's top
    goal and priority each second, with:
    - a pistol shot at 10 m and at 30 m;
    - a car driven at a soldier at 15 m/s;
    - the player driving off from 20 m.

## Function index

| Address | Name |
|---|---|
| 0x822F8270 | `Ai_UpdateMinds` |
| 0x822D9C10 | `Mind_Update` |
| 0x822DDF50 | `Mind_UpdatePercepts` |
| 0x822DBD60 | `Mind_GetOrAddPercept` |
| 0x822DC410 | `Mind_FindPercept` |
| 0x822DC468 | `Goal_ToWorldState` |
| 0x822D90D8 | `Mind_Plan` |
| 0x822DBFF0 | `Mind_PostScriptGoal` |
| 0x822D0258 | `Goals_Post` |
| 0x822CF7C0 | `Goals_Insert` |
| 0x822CFCB0 | `Goals_DecayAndSort` |
| 0x822D03D8 | `Goals_PostIdle` |
| 0x822D0FA8 | `Goals_MakeIdle` |
| 0x822D12A8 | `Goals_FollowMode` |
| 0x822B1780 | `Goals_ScriptedWins` |
| 0x822D09E0 | `Goals_MarkStarted` |
| 0x822D0860 | `Goals_PopTop` |
| 0x822CEF18 | `Goals_QueueScripted` |
| 0x822D6300 | `PerceptMap_Find` |
| 0x822D5118 | `Percept_CopyFromStimulus` |
| 0x822D5BF8 | `Percept_SetFeeling` |
| 0x822CED18 | `Percept_GetFeeling` |
| 0x822F9438 | `Mind_SetFeelingToward` |
| 0x82163CE0 | `Attitude_FlagsFor` |
| 0x822DE380 | `PerceptHandler_VehicleEntry` |
| 0x822E0988 | `PerceptHandler_Threat` |
| 0x822DE528 | `PerceptHandler_Events` |
| 0x822DF388 | `PerceptHandler_Sounds` |
| 0x822DF988 | `PerceptHandler_Vehicles` |
| 0x822E02A0 | `PerceptHandler_DodgeVehicle` |
| 0x822E07A0 | `PerceptHandler_Kind10` |
| 0x822E0D68 | `PerceptHandler_Targets` |
| 0x822E1DD0 | `PerceptHandler_Alarm` |
| 0x822E1CE0 | `PerceptHandler_FireLines` |
| 0x822BF040 | `Mind_BuildFireLines` |
| 0x822D71A0 | `Mind_Shout` |
| 0x822D4E98 | `Ai_MakeCall` |
| 0x82312340 | `lua_Ai_EveryoneOut` |
| 0x822FB0E0 | `Ai_ElapsedMs` |
| 0x822DDCF8 | `Mind_AddDanger` |
| 0x822D6AD8 | `Mind_AddGlance` |
| 0x822C05B0 | `Mind_AddSidestep` |
| 0x822E8820 | `Mind_UpdateEyePoint` (head node 0x705C4508, else 1.6 m up) |
| 0x822ED448 | `Vehicle_IsUsable` (over half health) |
| 0x822EBF58 | `Vehicle_CanBeEntered` (not reserved, up 0.75 or more) |
| 0x822D7498 | `Mind_Leash` |
| 0x822D2920 | `Ai_PostMessage` |
| 0x822D2988 | `Ai_PostMessage2` |
| 0x822EA340 | GOAP plan setup (called by `Mind_Plan`) |

## Still open

- Which call each of 0x822DAA18, 0x822C95D8 and 0x822D8890 makes, and
  which player actions send sub-kind 0x40 (0x8242E7A0).
- What sets flag 0x8000000 on a person's stimulus (entry 8).
- What the 5 s and 7 s gates do.
- Who reads the crowding value +0x808.
- The mind's sense and think helpers 0x822E2000, 0x822DADA0, 0x822D8890,
  0x822DDA20 and 0x822D9688.
