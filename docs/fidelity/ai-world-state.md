# The AI world state, plan nodes and target points

This page covers the uncited functions of 0x822E8000-0x822EFFFF of the
Xbox 360 program. Its main find answers an open question of
[ai-planner.md](ai-planner.md): **which code sets the planner's state
bits** for a person as they are now. It also covers:

- the planner's node helpers, the task registry and the one forced
  chain (run, stop, board);
- where a soldier aims on a target's body;
- how a person rates their weapons against a target;
- smaller helpers (direction estimates, point boxes, maps).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `wstate-2026-12-02`). Bits are numbered as in
`ai_plan.rs` and [ai-planner.md](ai-planner.md): bit n is mask
`1 << (n - 1)`.

## Summary

- Traced: **`Mind_BuildWorldState`** 0x822E97F0 builds the current
  state, a pair of 64-bit masks (known, value). Bits 1 to 59 are all
  known, and all false unless set below:

  | Bit | Set when | Name in `ai_plan.rs` / ai-planner.md |
  |---|---|---|
  | 1 | stance (4 bits from bit 11 of mind +0x14) is neither 1 nor 2 | `STANDING` |
  | 2 | stance 1, or the person's template is 0x1E5B33F7 | Open (Inferred: crouched) |
  | 3 | stance 2 | Open (Inferred: prone) |
  | 4 | flag 0x80 of mind +0x70D | airborne |
  | 5 | seat kind (top byte of +0x14) is 0 | `ON_FOOT` |
  | 6 | in a vehicle (+0x39C set) | seated in a vehicle |
  | 7 | in a vehicle, seat kind 3 | helicopter |
  | 8 | in a vehicle, seat kind 2 | tank |
  | 9 | in a vehicle, seat kind 4 | boat |
  | 10 | in a vehicle, seat kind not 0, 6 or 7 | `IN_VEHICLE` (at the controls) |
  | 11 | seat kind 7 | on a mounted gun |
  | 12 | seat kind 6 | riding as a passenger |
  | 13 | always | `ARMED` |
  | 14 | the held weapon's record (+0x4E8, flag 0x800 at +0x3EC) | Open |
  | 21 | speed under **1.45** | `STOPPED` |
  | 24 | speed over **5.0** | Open (Inferred: fast) |
  | 44 | +0x7FC set | has a target |
  | 45, 46, 47 | +0x804, +0x800, +0x808 set | Open |
  | 58 | flag 1 of +0x18 | target getting away |

  Bit 53 is cleared every time. Speed is the length of the velocity at
  +0x37C.
- Traced: the **forced chain** (`Plan_ForceBoardChain` 0x822EB0E0).
  When the goal wants bit 10 (at the controls) and the person is on foot
  (bit 5), the plan is built from the tasks `HumanRun`, `HumanStop`,
  `HumanBoard` (hashes 0xA1EC6483, 0x2B9EF078, 0x3FA59950, found by
  hashing the task names) instead of a search.
- Traced: **where to aim on a target** (`Target_PickPartPoint`
  0x822ECB80). Among the target's aim parts with weight above 0
  (component 0x836565A4), it finds the part's body box and takes its
  centre across. The height is picked at random in the **lower 75%** of
  the box.
- Traced: **weapon against target** (`Weapon_EffectAgainst` 0x822EEDC0):
  the damage table value for the weapon's damage kind, averaged over the
  target's parts (with a second kind when the weapon has one), times the
  weapon's factor (+0x14). With no parts, one lookup is used.
- Traced: **weapon reach** (`Mind_WeaponReachScore` 0x822EF780): over the
  person's up to 4 weapons, 1 when one reaches the target (range +0x24 at
  least the distance), else 0.5 if any is held. In a seat other than on
  foot or a passenger's, when 0x822EF8C8 says no, the answer is **0.05**.
- Traced: `Mind_CollectWeapons` 0x822EE488 fills those 4 weapon records
  from the person's weapon list (store 0x83656B58), and keeps the first
  weapon of kind 1 apart (+0x4EC).
- The port: `ai_plan.rs` has the bits and the search, but no code builds
  a person's current state from the game; its tests set bits by hand.

## Plan nodes and the task registry (recovered code)

- `TaskRegistry_Init` 0x822EB298 clears the registry (0x8363E328,
  entries of 0x90 bytes, count at +0x925C), sets up 120 blocks of 0x80
  bytes and a node pool (512, 48, 256, 0x3000). `TaskRegistry_Find`
  0x822EB240 finds a task by name hash.
- `PlanNode_Alloc` 0x822EAF30 takes a node from the pool and copies the
  task's state masks. `PlanNode_Recompute` 0x822EA278 copies the task's
  state and sets the cost to `weight × multiplier + weight + parent's
  cost` ([ai-planner.md](ai-planner.md)). `PlanNode_SetParent`
  0x822EA1F8 and `PlanNode_RelinkIfCheaper` 0x822EA2E0 keep the cheapest
  parent; `Plan_PrependTask` 0x822EB070 adds a task in front of a chain.

## Helpers (recovered code)

- **Direction estimates** (`DirEstimate_Add` 0x822EB810,
  `DirEstimate_Finish` 0x822EB898, `DirEstimates_Reset` 0x822EB9C0,
  `DirEstimates_Combine` 0x822EBA68): weighted sums of directions,
  normalised, with a confidence held to 0..1 and a floor (+0x1C) that
  resets to `(5 - t) × weight × 0.2`. Inferred: where a threat is.
- `Mind_RefreshTracked8` 0x822EB730 clears 8 tracked records of 100
  bytes but keeps the object and its timer, which counts down by the
  frame and is held to 0..3 s.
- `Mind_MsSinceStampCapped` 0x822E8060: milliseconds since the stamp at
  +0x3A0, at most 50.
- `MindLevel_SetCut` 0x822E8CA8: setting flag bit 31 of +0x74 cuts the
  level at +0x6C to 0.4 of itself and clears +0x70; the output +0x64 is
  `min(1, 0.5 × level + extra)`.
- `Mind_SetViewFromComp` 0x822E8718 copies two values and a cone (the
  cosine of half the angle in degrees, from the sine table 0x82B56558)
  from component 0x83653694.
- **Point boxes** (`PointBoxes_Init` 0x822E8D10, singleton 0x83134284,
  `PointBoxes_Ctor` 0x822E83B0, `PointBoxes_Add` 0x822E91F0,
  `PointBox_MergeIfOverlap` 0x822E9080, `PointBox_Copy` 0x822E9338,
  `PointBoxes_Submit` 0x822E93A8): groups of points get a bounding box;
  overlapping boxes merge (up to 32 points each, 128 boxes); each box's
  points go to system 0x831334B0. Open: what that system is.
- `Segment_ClipBox` 0x822EBB28 (a segment against a box: miss, inside,
  hit and where), `Math_ClosestPointOnLine` 0x822EBEB8, `Vec3_GridHash`
  0x822EC690, `SortPtrsByFloat8` 0x822E8258, `Map64_Find` 0x822E80E0,
  `Map64_Remove` 0x822E8148, `Map128_Remove` 0x822EB3D0.
- `WeaponList_IsPreferred` 0x822EE5D0 compares a weapon with the others
  of the same slot kind by `ControllerWeapon`'s priority (+8). Inferred.
- `Weapon_FirePointAhead` 0x822EFC70: the weapon's fire hardpoint (or
  the object's transform) moved forward by a distance.

## The port today

| What | 360 | Rust |
|---|---|---|
| Current state bits | built each plan from seat, stance, speed, target | set by hand in tests |
| Board a vehicle on foot | forced chain run, stop, board | search |
| Aim point on a target | a weighted part's box centre, height random in the lower 75% | not checked |
| Weapon choice | damage table averaged over parts; reach 1 / 0.5 / 0.05 | not checked |

## Port checklist

1. Build the planner's current state as in the table: seat kind and
   stance from the person, stopped under 1.45, bit 24 over 5.0, target
   bits from the mind.
2. When the goal is "at the controls" and the person is on foot, plan
   `HumanRun`, `HumanStop`, `HumanBoard` without searching.
3. Aim at the centre of a weighted aim part, at a random height in the
   lower 75% of its box.

## Measurement

Coverage: 36 functions newly cited (all named, tag `wstate-2026-12-02`):
7,755 to 7,791 of 38,832 functions (19.97% to 20.06%). Also renamed
0x822D2B20 to `Chatter_FromStimulus` (it reads a stimulus record).

For the port: plan for a soldier standing next to a car with the goal
"board" and compare the chain (360: run, stop, board).

## Still open

- Bits 2, 3, 14, 24, 45 to 47 (Inferred names only for 2, 3 and 24).
- Template 0x1E5B33F7, which always counts as bit 2.
- The system at 0x831334B0 that takes the point boxes.
