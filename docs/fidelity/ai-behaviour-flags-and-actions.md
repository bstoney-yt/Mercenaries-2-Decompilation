# AI behaviour flags, action posts and danger sectors

This page covers the uncited functions of 0x822D0000-0x822D7FFF of the
Xbox 360 program:

- the **`AiBehavior` switches** as the code stores them: fifteen named
  bits, fourteen of them now named;
- the **action posts** a mind makes for its person (aim, fire, use the
  second weapon, stop, handbrake), each also sent to the other machine
  in a networked game;
- the **remarks** a stimulus makes a person say, and the remark to
  gesture table;
- the **danger sectors**: eight compass sectors that remember where
  danger came from, fade, and give a way out;
- the mind's reset, its ten timers and its percept map.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `aibehav-2026-12-02`). Minds and goals are in
[ai-minds.md](ai-minds.md); chatter in
[chatter-manager.md](chatter-manager.md); the move queue in
[ai-state-tree.md](ai-state-tree.md).

## Summary

- Traced: **`AiBehavior_SetFlag`** 0x822D7800 sets or clears one bit of
  a person's behaviour word (+0xC) by the name's hash, then tells the
  owner (virtual +8). Names found by hashing words (m2-assets
  `name_hash`):

  | Bit | Hash | Name |
  |---|---|---|
  | 0x1 | 0xBCBDA7AF | Open |
  | 0x2 | 0xBF5884FA | `Pacifist` |
  | 0x4 | 0x9EC06B6E | `VIP` |
  | 0x8 | 0x66FDB15E | `NoCrouch` |
  | 0x10 | 0x236D1336 | `NoProne` |
  | 0x20 | 0x26EB8797 | `NoAlarm` |
  | 0x40 | 0xE944802F | `NoHorn` (named in round 36, [weapon-mounts-and-inventory.md](weapon-mounts-and-inventory.md)) |
  | 0x80 | 0x1BD4FD36 | `NoCapture` |
  | 0x100 | 0x41C67E5E | `NoReport` |
  | 0x200 | 0x6A96B9B9 | `NoCover` |
  | 0x400 | 0x742B02B4 | `NoVehicle` |
  | 0x800 | 0x6B6B8DAA | `NoTurret` |
  | 0x1000 | 0xC51BFDF9 | `NoGrenades` |
  | 0x2000 | 0x57F92DF7 | `NoFollow` |
  | 0x4000 | 0x528A268C | `NoExitVehicle` |

  An unknown hash changes nothing.
  The template sets twelve of the bits from its `AiLimits` record;
  `VIP`, `NoCover` and bit 0x1 come only from scripts
  ([scripted-mind-setup-and-hearing.md](scripted-mind-setup-and-hearing.md)).
- Traced: the **action posts** (`AiAct_*`). Each acts on the person's
  weapon or the move bus (0x83238F90), then, in a networked game with
  more than one player, sends a message of its own kind to the host:

  | Post | Function | Does | Net kind |
  |---|---|---|---|
  | Aim at a point | `AiAct_AimAt` 0x822D22B8 | move bus kind 2 with the point; first weapon's aim point | |
  | Release the first weapon | `AiAct_ReleasePrimary` 0x822D2620 | aim point, trigger off, stop firing | 5 |
  | Use the second weapon | `AiAct_UseSecondary` 0x822D2728 | only if it can be used; trigger on | 3 |
  | Release the second weapon | `AiAct_ReleaseSecondary` 0x822D2810 | aim direction, stop firing with a strength | 2 |
  | Human action | `AiAct_HumanAction` 0x822D2550 | the action on the animation bus 0x8323F3C8 | 7 |
  | Stop | `AiAct_MoveStop` 0x822D2480, `AiAct_MoveStopPlain` 0x822D24F0 | move bus kind 3 (flag 2, 1 or 0) | |
  | Move kinds 3 and 4 | `AiMove_PostKind3Synced` 0x822D49B8, `AiMove_PostKind4Synced` 0x822D4AA8 | move queue 0x831BB988 | 8 |
  | Handbrake | `AiAct_Handbrake` 0x822D30F8 | vehicle control 0x37086E0A = 1 | |

- Traced: **remarks from a stimulus** (`Chatter_FromStimulus` 0x822D2B20,
  through `Chatter_Post`). By the stimulus's kind bits:

  | Stimulus | Remark | Range |
  |---|---|---|
  | kind bit 0 clear, value under 10 | 0x939E5ED5 (Open) | 25 m |
  | kind bit 0 clear, value 10 or more | `Spot` (0x7962CAF5) | 25 m |
  | object event 0x20 | `Damage` (0xF4434ADE) | 50 m |
  | object event 0x28 | `Destroy` (0x8AE3D3BD) | 50 m |
  | kind 0x38 | `Hijack` (0xAC892801) | 50 m |

- Traced: **remark to gesture** (`Ai_RemarkToAction` 0x822D29F8):
  eight remarks have a gesture posted on the animation bus, among them
  `Bump` (0x438C974D) to 0xFD57407C and `Spot` to 0x11B930DC.
- Traced: **danger sectors**. A person keeps eight sectors (by the sign
  of x and z and which is larger; `Sector_FromDir` 0x822D6EE0), each
  with a direction, a strength and a flag.
  - **Fading** (`DangerSectors_Decay` 0x822D6DE8): each strength is
    multiplied by **0.986** per step; a timer (+0xA0) counts down, held
    to 0..5 s.
  - **Merging** (`DangerSectors_Merge` 0x822D6F68): strengths combine
    as `1 - (1 - a)(1 - b)`, flags are joined, a flagged direction is
    copied, the timer takes the larger.
  - **Way out** (`DangerSectors_Flee` 0x822D6B60): from the threat's
    sector, look up to 4 sectors either way for a flagged one. If it is
    found and its heading differs from the threat's by more than 0.05,
    clear it and make a move order (kind 4, speed **0.4**) to the
    person's place plus **50 m** along it.
- Traced: **ten mind timers** (`MindTimers_Init` 0x822D7118): each
  starts at 0 with a period of **8 to 10 s** at random (the second is
  halved, 4 to 5 s); `MindTimers_Tick` 0x822D7238 counts them down.
  They sit in the AI object at +0x1778 (periods at +0x17A0), not at the
  mind's +0xC58: `Mind_Ctor` 0x822D82C8 passes word 0x5DE, and the
  per-frame update 0x822D9C10 ticks +0x1778 by +0x1160.
- Traced (2026-12-09): **what the timers gate**. `MindTimers_Emit`
  (0x822D71A0, scale, timer index, object, kind) does nothing while its
  timer is above 0. Otherwise it makes a point stimulus at the object
  (`Stimulus_CreateAt` via 0x822D4E98: seen within scale x 40 m, heard
  within 1.2 x that, kind bits `kind & 0x78 | 5`), restarts the timer
  from its period, and rolls a new period of 8 to 10 s. So each AI
  object sends each of these stimuli at most once per 8 to 10 s:
  - timer 0, kind 0x18, scale 0.8: the mind's update 0x822D8890;
  - timer 1, kind 0x58, scale 0.7: the drive step 0x822C95D8 and the
    message handler 0x822DC468;
  - timers 8 and 9, kinds 0x60 and 0x68, scale 0.7: the remark step
    0x822DAA18 (8 for message 0x939E5ED5, else 9);
  - timer 7, kind 0x48, scale 0.8: 0x822DADA0 tests and restarts it
    itself.
  What each kind means to the minds that sense it is not known, so the
  port has no consumer for them.
- The port: `m2-engine/src/ai.rs` reads ten of the switches from the
  template database; it lacks `VIP`, `NoReport`, `NoCover` and `NoHorn` and the
  unnamed bit. It has no danger sectors and does not mirror AI
  actions over the network (co-op is parked).

## The mind (recovered code)

- `Mind_ResetState` 0x822D6560 resets the goals, the sixteen 0x48-byte
  records from +0x290 (times -1, distances 9e9) and the follow state,
  then `Mind_SetFollowTarget` 0x822D0188 with none. That one stores the
  target (+0x78C), clears the move point and posts the idle goal, in
  mode 1 when the target is live (+0x7BC 0 or more, flag 0x40 of +0x7C4
  clear).
- `Record_IsLive` 0x822D66A8 is the same test on a 0x20 record: time 0
  or more, flag 0x40 clear, and above 0.0001.
- `Percept_IsStrong` 0x822D5370: a percept counts when it is a sighting
  with an object and the mind is not running it, or its strength (+0xAC)
  is at least **0.99** (or 0.01 when flagged).
- `PerceptMap_RemoveKey` 0x822D6368 (128 slots), `PerceptMap_Delete`
  0x822D5D48 and `PerceptMap_DeleteForObject` 0x822D5DD8 (up to 128 of
  one object's) drop percepts.
- `Usable_CallUse` 0x822D2D28 and `Usable_CallUnUse` 0x822D1BF0 call the
  usable's script functions `Use` (with 0.033) and `UnUse`;
  `Mind_UnUseAll` 0x822D1C98 lets go of every usable the person holds,
  or else every linked one.
- `ScriptedMind_Dtor` 0x822D6700 and `ScriptedMind_DeletingDtor`
  0x822D6760 release a script callback held at +0x748.
- `NetRef_Pack` 0x822D1FD0, `NetAiMsg_Init` 0x822D2138 and
  `NetAiMsg_SetSender` 0x822D2198 build the network message.
- `AiMove_PostPoint` 0x822D4960 posts a move with a point;
  `Queue8326E7F8_Push` 0x822D4F70 adds to a 256-entry queue under a lock.
- `AiInfractions_SubjectIndex` 0x822D1E48 (named earlier) finds a
  subject in the tracked list.

## The port today

| What | 360 | Rust |
|---|---|---|
| Behaviour switches | 15 bits, 14 named | 10 read |
| Remarks from stimuli | `Spot`, `Damage`, `Destroy`, `Hijack` at 25 / 50 m | not checked |
| Danger sectors | 8, fade 0.986, `face` goal at 50 × the way, 0.4 | `m2_engine::danger`, wired into minds (2026-12-09) |
| Mind timers | 10, 8 to 10 s; each rate-limits one of the AI object's own stimuli (`MindTimers_Emit` 0x822D71A0) | not ported: the port's senses have no consumer for these stimulus kinds |

### Danger sectors, port today (2026-12-09)

A re-read of 0x822D6B60 and its caller 0x822D9688 corrects the summary
above. The order it posts is kind 4, which is **`face`** in the goal names
(0x82B77E38). It is not a flee. Its priority is 0.4, its decay 1, and its
point is the person's place plus 50 × the sector's way as noted (the way
from him to what happened, not made unit). The search from his facing
sector looks at offsets 0 to 3 either way and wraps by 7. So from sector
0 it never reaches 7. The timer is set to 5 s after a look, and a look
waits until it is under 0.0001. Those who note a sector:

- `0x822DE380` (sighting records): 0.4.
- `0x822DE528` (the event percepts' other kinds): 0.4.
- `0x822E02A0` (a vehicle whose way to him is clear): 0.5.
- `0x822DF988` (sounds while idling): the sound's strength.

In the port (`m2_engine::danger`, `Npc::look_at_danger`):

- Wired: every event he hears notes 0.4 toward it. At ease (not alert,
  no target), idling, with the step under 0.5 s, he faces the nearest
  flagged sector.
- Inferred:
  - mind state 0 is read as not alert and no target;
  - the goal flag +0x34 is read as idling;
  - the `face` goal ends once he faces its point (within 0.05 rad);
  - only posted guards turn, since that is where the port reads a
    facing goal.
- Not wired: sightings, vehicles, and sharing between people (merge is
  ported but unused).

## Port checklist

1. Read `VIP`, `NoReport` and `NoCover` with the other `AiBehavior`
   switches.
2. Keep eight danger sectors per person; fade them by 0.986 per step,
   merge by `1 - (1 - a)(1 - b)`, and flee 50 m along the nearest
   flagged sector at speed 0.4.
3. Say `Spot`, `Damage`, `Destroy` or `Hijack` on those stimuli, heard
   within 25 or 50 m.

## Measurement

Coverage: 37 functions newly cited (36 named, tag
`aibehav-2026-12-02`, and `AiInfractions_SubjectIndex`, named earlier):
7,718 to 7,755 of 38,832 functions (19.88% to
19.97%). Names for 13 of the 15 behaviour bits (10 already in the port).

For the port: count the templates whose `AiBehavior` sets `NoCover`,
`NoReport` or `VIP` (none read today).

## Still open

- Bit 0x1 and remark 0x939E5ED5.
- What the step of `DangerSectors_Decay` is (per frame or per think).
- Move kinds 3 and 4 on queue 0x831BB988.
