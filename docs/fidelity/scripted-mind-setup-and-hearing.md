# A person's mind: set-up, behaviour switches and hearing

This page covers the uncited functions of 0x822D8000-0x822DFFFF of the
Xbox 360 program. They belong to the scripted mind (the AI person's
mind):

- its constructor and destructor;
- how the **`AiBehavior` switches come from the template**, and what
  three of them do when applied;
- how a person picks the **loudest sound** they hear;
- the vehicle checks at each think;
- smaller steps on percepts and goals.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `smind-2026-12-02`). The switches are in
[ai-behaviour-flags-and-actions.md](ai-behaviour-flags-and-actions.md);
minds and goals in [ai-minds.md](ai-minds.md); sensing in `m2-engine`
`ai_sense.rs`.

## Summary

- Traced: **switches from the template** (`AiBehavior_FromTemplate`
  0x822D97B8). The template's `AiLimits` record (component 0x836535FC)
  is read field by field into the behaviour word:

  | Field | Bit | Switch |
  |---|---|---|
  | +0x00 | 0x8 | `NoCrouch` |
  | +0x04 | 0x10 | `NoProne` |
  | +0x08 | 0x20 | `NoAlarm` |
  | +0x0C | 0x40 | `NoHorn` |
  | +0x10 | 0x80 | `NoCapture` |
  | +0x14 | 0x100 | `NoReport` |
  | +0x18 | 0x400 | `NoVehicle` |
  | +0x1C | 0x800 | `NoTurret` |
  | +0x20 | 0x1000 | `NoGrenades` |
  | +0x24 | 0x2000 | `NoFollow` |
  | +0x28 | 0x4000 | `NoExitVehicle` |
  | +0x2C | 0x2 | `Pacifist` |

  Bits 0x1, 0x4 (`VIP`) and 0x200 (`NoCover`) never come from the
  template. Only scripts set them (`AiBehavior_SetFlag`).
- Traced: **applying the word** (`AiBehavior_Apply` 0x822DD6A0).
  - Bit **0x1** resets the person to idle (`Mind_ResetToIdle`
    0x822DD5C0): the idle goal goes in, an unscripted plan is dropped,
    and seven counters go down by one. Open: the switch's name (hash
    0xBCBDA7AF).
  - **`Pacifist`** clear sets flag 0x80 of +0xC44 (Inferred: may
    fight).
  - **`VIP`** set puts the alert class (+0xC38) at 0. Otherwise the
    class is:
    - 3 when flag 0x1 of +0x17DC is set;
    - 1 for a helicopter pilot or when flag 0x1 of +0xC70 is set;
    - 2 otherwise.
  - `Mind_NeedsReplan` 0x822D98E8: a person replans when they hold any
    goal other than `report` (0x25), or when their word differs from
    the template's.
- Traced: **the loudest sound** (`Mind_PickLoudestSound` 0x822DAB78).
  This runs only when the last pick's timer (+0x166C) has run out. Over
  the person's live stimuli that are sounds (kind bits 0-2 equal to 3,
  or flag 0x4000000), each strength is cut by distance:

  | Distance | Strength × |
  |---|---|
  | up to 2 m | 1 |
  | 2 to 5 m | 0.75 |
  | 5 to 10 m | 0.5 |
  | over 10 m | 0.25 |

  - Kinds 0x10 and 0x18 (`PerceptKind_IsKind10` / `IsKind18`) count
    **double**, and a second value they carry (+0xB8) is ×5.
  - The strongest becomes the heard sound for **5 s**, and its percept's
    time is refreshed.
- Traced: **vehicle state at each think** (`Mind_RefreshVehicleState`
  0x822D8F10). For a passenger or a gunner (seat target kinds 6 and 7),
  a hostile boarder (`Mind_HostileBoarder`) makes the person take goal
  **`exit`** (0x1D) at priority **9.0**, and holds the boarder's percept
  for 3 s. `Mind_ValidateVehicleTarget` 0x822D8DF0 drops a vehicle
  target that can no longer be entered. A rider's target is also
  dropped when its value at +0xFFC (Inferred: a distance) is 5 or more,
  or when it is held by someone
  the person's attitude marks hostile (flag 4).
- Traced: **percept levels** (`Mind_UpdatePerceptLevels` 0x822DBB38).
  - For each of the person's percepts, a flagged one has its strength
    cut to 0.4 of itself and its extra cleared.
  - The level is `min(1, 0.5 × strength + extra)`, the same as
    `MindLevel_SetCut` ([ai-world-state.md](ai-world-state.md)).
- Traced: **the alert value** (`Mind_UpdateAlertValue` 0x822DA768). A
  value (+0xC3C) is multiplied each update by a factor for the alert
  class: 0.9, 0.8, 0.6, 0.4 or 0.2 for classes 0 to 4, else 0.5. At the
  controls of a vehicle the factor moves 40% of the way to 1. The value
  then grows by an amount that depends on the time step and on two job
  ratings (0x82175F70).
- The port: `m2-engine` `ai.rs` reads the switches by name, so the field
  order does not matter to it. It has no loudest-sound pick with
  distance bands (passengers with a hostile boarder: the table below).

## The mind (recovered code)

- `ScriptedMind_Ctor` 0x822D82C8 and `ScriptedMind_CtorForObject`
  0x822D8580 build a mind:
  - from a template copy (`ScriptedMindBase_CopyCtor` 0x822D84F0);
  - with `Mind_Ctor` at +0xC58, ten `MindTimers`, 0.3 at +0x1664 and
    50.0 at +0x1814;
  - then `AiBehavior_Apply`.

  `ScriptedMind_Dtor2` 0x822D8720 posts a stop on the move bus, destroys
  the plan and frees the parts.
- `Mind_ForgetRemovedObjects` 0x822D9B78 drops the percepts of every
  object in the removed list (0x8364C5F0) and clears them from 40 slots.
- `Mind_ReactToNewStimuli` 0x822DAEE8 makes a remark on each new contact
  stimulus (`Chatter_FromContact`, 100 m), up to 1,000.
  `Mind_ScanStimulusCell` 0x822DB7A8 filters a grid cell's stimuli by
  the person's two masks.
- `Mind_AddSyntheticPercept` 0x822DBEF8 makes a percept with a fresh
  negative id (counting down, wrapping at −2,000,000,000).
  `Mind_AbortGoal` 0x822DC200 ends a goal and its plan.
- `Percept_ClosenessScore` 0x822DA668 scores a nearby offset as
  `36 / (x² + (y/8)² + z² + 36)`, taken after the offset is shrunk by
  `2 / (|d| + 2)`. It keeps the larger of that score and the one given.
- `Record164_Copy` 0x822DA518, `HumanJobDistance_DeletingDtor`
  0x822DA720, `ScriptedMind_DeletingDtor2` 0x822D84A0.

## The port today

| What | 360 | Rust |
|---|---|---|
| Loudest sound | strength × 1 / 0.75 / 0.5 / 0.25 by 2, 5, 10 m; 5 s hold | `stimulus::Loudest` (2026-12-09): minds scan toward the pick; strength is the sense record's hearing (inferred), no kind doubled |
| Passenger with a hostile boarder | goal `exit` at 9.0 | put out as she sits down (`ride::board`, 2026-12-09; the crew keeps no minds), and as a scripted hijack completes ([gap note](gaps/hijack-invincibility-and-occupants.md)) |
| `VIP`, `NoCover`, bit 0x1 | script-only | not read |

## Port checklist

1. Pick the heard sound by strength cut to 1, 0.75, 0.5 or 0.25 at 2, 5
   and 10 m, with kinds 0x10 and 0x18 doubled. Hold it for 5 s.
2. Make passengers and gunners take goal `exit` (priority 9.0) when a
   hostile boards.
3. Keep `VIP`, `NoCover` and bit 0x1 out of the template read; only
   scripts set them.

## Measurement

Coverage: 22 functions newly cited (all named, tag `smind-2026-12-02`):
7,984 to 8,006 of 38,832 functions (20.56% to 20.62%).

For the port: fire a shot 8 m from a soldier and another 3 m away at the
same time, and check which one they turn to (360: the nearer, at 0.75
against 0.5).

## Still open

- Switch 0x1's name (hash 0xBCBDA7AF).
- What the alert value (+0xC3C) drives.
