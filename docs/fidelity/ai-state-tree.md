# The AI state tree, interest scoring and the stimulus pool

This page covers the uncited functions of 0x822F0000-0x822FFFFF of the
Xbox 360 program, the end of the AI block:

- the **state tree** that every AI brain is built from: how a state
  thinks on its own clock, and the four ways a state picks which of its
  children run (first that fits, weighted random, all that fit, in
  turn);
- **interest scoring**: how a person picks the most interesting object
  near them, weighted by how hostile it is;
- the **stimulus pool**: how many stimuli can live at once, their ids and
  the point a person is seen from;
- the AI manager's start and stop, its watchers and the fading of what a
  mind remembers (named, partly read).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `aistate-2026-12-02`). The pedestrian brain built on
this tree is in [civilians.md](civilians.md) and
[pedestrian-movement.md](pedestrian-movement.md), which called this code
"the brain's generic state-tree code"; stimuli are in
[stimuli.md](stimuli.md); minds and goals in [ai-minds.md](ai-minds.md).

## Summary

- Traced: a **state** (`AiState_Ctor` 0x822FBB50) has a name (up to 31
  characters, hashed), flags, a list of children and **two clocks**: one
  for thinking and one for choosing among its children. Each clock has
  **four periods, one per detail level** of the mind that owns it
  (the mind's +0x74). The thinking clock starts at a random point in its
  period, so states made together do not think on the same frame.
- Traced: a state thinks only when its period has passed
  (`AiState_Tick` 0x822FBDB0); between times it does nothing. A period
  of 0 means every frame.
- Traced: a child state can be barred by detail level: flags 0x100 and
  0x200 give the lowest level it runs at (0 to 3), and without flag
  0x400 it also needs the mind's +0x78 to be set. Flag 0x8 turns it off.
- Traced: **four ways to choose** children, each run on the choosing
  clock. A child is a candidate when its score (virtual +8) is above 0
  and it agrees to start (virtual +0xC).

  | Way | Function | Rule |
  |---|---|---|
  | First | `AiSelector_First` 0x822FC168 | the first candidate in list order |
  | Weighted | `AiSelector_Weighted` 0x822FCE78 | keep the running child while it is still a candidate; else a random pick weighted by score, over up to 100 children |
  | All | `AiSelector_All` 0x822FD310 | every candidate runs |
  | In turn | `AiSelector_Cycle` 0x822FCCE0, `AiSequence_Next` 0x822FCDD0 | the next candidate after the one that finished, wrapping round when the state says so (+0x70) |

- Traced: each update (`AiState_Update` 0x822FC490) a state stops the
  children no longer chosen (their exit, virtual +0x1C; a child marked
  temporary, flag 0x40, is then deleted), starts the newly chosen ones
  (virtual +0x18), and steps the running ones (virtual +0x10). A child
  returns 0 to carry on. When it returns 1 or its own name it has
  finished: it is stopped and the state picks what comes next (virtual
  +0x3C). Any other result stops every running child and is passed up.
- Traced: **interest** (`Interest_PickBest` 0x822F2898). For each object
  on the interest list (0x83658534), its class weights are summed (held
  to **1.5**), multiplied by a scorer, and then by a **hostility
  factor** `1.1 - (3 - 2r) r²`, where `r = (relation + 100) / 200`. So an
  enemy (relation -100) counts **1.1**, a neutral (0) **0.6** and a
  friend (100) **0.1**. The highest score above 0.001 wins.
- Traced: three scorers (`InterestEval_*`). The band scorer gives
  `a/(a + d²) - b/(b + d²)`, which is high at middle distance and low
  very near and far. The facing scorer favours objects in front of the
  person (2 m up) that face back at them, falling off with distance. The
  approach scorer fades to 0 at 20 m (`1 - 0.05 d`).
- Traced: at most **975** stimuli live at once (`Stimulus_Alloc`
  0x822F13D0). Point events take ids from a pool of **4,096** negative
  ids (`StimulusIds_Init` 0x822F3AE8).
- Traced: a person is seen and heard from a point raised by a height
  for their stance (`Stimulus_HeadXform` 0x822F3F70, table 0x82DE8B30;
  the first entry is **1.6 m**), not from their feet.
- The port: its AI brains are written as Rust state machines; it has no
  state tree with think periods by detail level, no interest scoring of
  this kind and no stimulus pool limit.

## The state tree (recovered code)

A state record holds, among others: the name (+0x4) and its hash
(+0x24), flags (+0x2C: 0x1 chosen, 0x2 running, 0x8 off, 0x20 and 0x40
temporary, 0x100 and 0x200 lowest detail level, 0x400 no +0x78 check,
0x800 unnamed), the thinking periods (+0x30..+0x3C) and timer (+0x40),
the choosing periods (+0x44..+0x50) and timer (+0x54), the parent
(+0x5C), the next sibling (+0x60), the first child (+0x64) and the root
(+0x68).

- `AiState_AddChild` 0x822FC0A8 and `AiState_RemoveChild` 0x822FC0F8
  keep the child list; either rebuilds the root's name index when the
  state is in a tree (`AiStateRoot_BuildIndex` 0x822FD7A0, a hash map
  sized to the next power of two of twice the named states).
- `AiState_FindChild` 0x822FBF70 finds a state by name hash anywhere
  below; `AiState_InitTree` 0x822FBF18 runs each state's set-up.
- `AiStateRoot_Start` 0x822FDD08 builds the index and sets the tree up
  once, then runs the root.
- `AiState_ExitChildren` 0x822FBD20 and `AiState_ExitActive` 0x822FC3E0
  stop running children.
- With profiling on (0x831342BC) each state times its enter, exit and
  think (`AiState_ProfiledEnter` 0x822FB900 and the rest); this is debug
  only.

`PathFollower_Ctor` 0x822FE4F0 makes the path follower of
[pedestrian-movement.md](pedestrian-movement.md) as a state named
`PathFollower`, with a value picked at random from a table of five
(0x82B77EF4, the first 0.13; Open what it is).
`PathFollower_NearEnd` 0x822FF028 says it is within **1.5 m** across the
ground of the last point once it is on the last leg. The move posts
(`AiMove_Post*`) send kinds 0, 3 and 4 with key 0x44C27FCB to queue
0x831BB988, and a stop to the move bus 0x83238F90.

## Interest scoring (recovered code)

`Interest_PickBest` 0x822F2898 takes a scorer and eight class weights.
For each object on the list it adds the weights of the classes the
object has, and moves on as soon as the sum passes 1.5 (then using
1.5). An object with no position in the world gets 0.2 times the sum;
otherwise the scorer (virtual +4) is called with the object's place,
and its result is multiplied by the sum. Then the hostility factor
above is applied, with the relation (`Relation_Get`, table 0x83647598)
from the person to the object.

| Scorer | Function | Score |
|---|---|---|
| Band | `InterestEval_Band` 0x822F1EE0 | `a/(a + d²) - b/(b + d²)` (a, b of the scorer) |
| Facing | `InterestEval_Facing` 0x822F1B68 | how far the object (2 m up) is in front of the person beyond a threshold, times how much the object faces back (c: 0.2 x (c + 1.1) up to c = 0.7, else 3.33 c), times `a/(a + d²)` |
| Approach | `InterestEval_Approach` 0x822F1D00 | `(1 - 0.05 d)` times how far it is in line beyond 0.7 (x 3.33), times a velocity term held to 1 |

Inferred: this picks what a person turns to look at; the look-at itself
is on [animation-components.md](animation-components.md). Open: who
calls it with which weights.

## The stimulus pool (recovered code)

- `Stimulus_SysInit` 0x822F3C18 clears the id cache and the 1,300-slot
  table and sets up the id pool. `Stimulus_Unsubscribe` 0x822F3E50
  leaves the seven queues stimuli are made from (contacts 0x8318C480,
  impacts 0x83175048, deaths 0x831B21C0, 0x83269628, object events
  0x831C2498, 0x83220B28 and 0x83224D60).
- `Stimulus_Alloc` 0x822F13D0 refuses when 975 are live or when flag
  0x82DE698F is set (Inferred: a network client); `Stimulus_Release`
  0x822F1650 gives the id back, unlinks the stimulus and lowers its
  tier's count; `Stimulus_ReleaseAll` 0x822F3A08 empties the four tiers.
- `StimulusIdCache_Insert` 0x822F5AF0 keeps 256 recent ids;
  `StimulusIdCache_Prune` 0x822F6508 drops the oldest once more than 128
  are held.
- `Stimulus_SetMotion` 0x822F3630 sets a stimulus's velocity from the
  object's body (or a component's speed, store 0x83652928, along its
  facing) and, once, the centre of its box.

## The AI manager (named, partly read)

- `Ai_Init` 0x822F9D58 and `Ai_Shutdown` 0x822F9E68 make and free the
  manager's parts (`PgSysAi`); `Ai_StartTimers` 0x822F9C40 and
  `Ai_StopTimers` 0x822F9CF0.
- `AiWatchers_Run` 0x822F86D8 calls each watcher a script registered and
  drops one-shot watchers whose test came true (`AiWatchers_Remove`
  0x822F6828); it then ticks each player's vehicle disguise.
- `AiMgr_DeliverEvent` 0x822F9260 hands an event (such as a finished
  chatter line's stimulus, see [chatter-manager.md](chatter-manager.md))
  to a mind, which keeps one at a time (+0x1734).
- `Mind_FadePercepts` 0x822FAEC8: each percept's strength is
  `min(1, 0.5 a + b)`. When it is refreshed without being seen (Open:
  the exact test), a is multiplied by 0.4 and b cleared; a percept
  flagged 0x20000000 whose strength reaches 0 is forgotten.
- `Ai_SortMinds` 0x822FB768 sorts the minds by a value at +0xC3C
  (Open: which).
- `Ai_DefaultBrain` 0x822F8998 gives a person brain kind 1 unless its
  record says otherwise.

## The port today

| What | 360 | Rust |
|---|---|---|
| Brains | one state tree; think and choose clocks per detail level | Rust state machines |
| Choosing | first, weighted, all, in turn | fixed in code |
| Interest | class weights to 1.5, scorer, hostility 1.1 to 0.1 | none of this kind |
| Stimuli | 975 at most, 4,096 event ids | no limit |
| Seen from | stance height (1.6 m standing) | 1.6 m for people and her, every stance (`npc.rs` `SEEN_FROM`, 2026-12-09); vehicles at their point |

## Port checklist

1. Give AI states think periods by detail level, starting each at a
   random point in its period, so far-off people think less often.
2. Pick what a person looks at by interest: class weights summed to at
   most 1.5, times the scorer, times `1.1 - (3 - 2r) r²` with
   `r = (relation + 100) / 200`.
3. Cap live stimuli at 975.
4. Put a person's stimulus at their stance height (1.6 m standing).

## Measurement

Coverage: 92 functions newly cited (91 named, tag `aistate-2026-12-02`,
and `AiMgr_CallReporterCallback` 0x822F6DB0, named earlier; the 8-byte
`CompTable_RecordSize_822F64D8` is not a counted function): 7,243 to
7,335 of 38,832 functions (18.65% to 18.89%).

For the port: count the people who change state on the same frame in a
crowd of 20 (360: spread by the random start; port today: check).

## Still open

- Which detail level each of the four periods is for, and what the
  mind's +0x78 is.
- Who calls `Interest_PickBest`, with which weights and scorer.
- What `PathFollower`'s random table value is.
- What `CompTables_CrossCall` 0x822F5268 does: it calls 27 functions
  for each of 27 others at start-up.
- What queues 0x83220B28 and 0x83224D60 carry, and what 0x831BB988's
  kinds 0, 3 and 4 are.
