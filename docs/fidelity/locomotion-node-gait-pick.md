# The locomotion node's gait pick and its inputs

This page is a deep read requested for the A-B-A gait flicker (issue
#1061, part of #698). It answers which inputs feed the gait picker at
0x82807F70, what smoothing sits upstream of it, and what its fixed
cut-offs are.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given in the project's Ghidra database (2026-12-03, tag
`loco-2026-12-03`). 0x82807F70 and 0x828070D0 had no function defined;
both are now created.

## Summary

- Traced: **the picker** (`LocoNode_PickGait` 0x82807F70, vtable slot
  +0x5C of the four node vtables at 0x8206D340, 0x8206D5D0, 0x82070228 and
  0x82070C98) takes the node, a speed and a carry flag. It has no state
  and no hysteresis:
  - Not carrying: it returns walk below threshold +0x15AC, jog below
    +0x15B0, run below +0x15B4, and sprint otherwise. Each comparison is
    a strict "less than".
  - Carrying: it returns the carry walk below +0x15B8, otherwise the
    carry jog.
  - The thresholds are set once per template by `LocoNode_SetPaces`
    0x828070D0 (halfway between the paces, as `blend.rs` already has).
- Traced: **its speed input** (`LocoNode_StepForward` 0x82808468) is the
  length of the node's move vector (+0x1568). The carry flag is bit 5
  of the human-state word (+0x3C).
- Traced: **where the move vector comes from** (`LocoNode_Step`
  0x828071A8, every frame):
  1. velocity = the physics proxy's velocity (its vtable +0x4C) minus
     its +0x3EC vector (`HumanPhys_GroundVelocity`; Inferred: the
     ground or platform it stands on).
  2. speed = the **level (XZ) length** of that velocity (`Vec3_LenXZ`
     0x8215E350). **It is not smoothed**: it is the raw value for this
     frame.
  3. direction:
     - In the normal mode it is the proxy's +0x160 vector
       (`HumanPhys_WantedMove`; Inferred: the wanted move).
     - In the aim-legs mode (+0x15EC) it is the node's smoothed heading.
     - When that direction is shorter than 0.1 (squared 0.01), the last
       frame's direction is kept.
  4. move vector = the level unit direction x speed. It is stored at
     +0x1568 only while moving.
- Traced: **standing.** The node stands (mode 2) when the move vector's
  **squared** level length is at most 0.01 (0x82052394), that is a speed
  of **0.1 m/s or less**. It also stands while the proxy's +0x184 equals
  1 (`HumanPhys_ModeIs1`) or bit 14 of the state's +0x3E is set.
  The port compares the speed itself with 0.01 (`blend::STILL`), so its
  standing cut-off is **10 times lower** than the 360's.
- Traced: **the only smoothing in the node** is on directions, never on
  speed:
  - The heading (+0x1564) turns towards the velocity's direction at no
    more than **720°/s** (0x820F939C x π/180). It is only measured when
    the level velocity's squared length is at least 1e-4 (0.01 m/s).
  - The leg angle (+0x1580, the move direction relative to the facing)
    eases each frame.
  - The lean (`LocoNode_UpdateLean` 0x82806D00): a turn rate of at
    least 0.1 rad/s at a speed of 1.5 m/s or more, held for 0.25 s in
    one direction. It moves at 4/s towards ±1, and back at 2/s. Its
    scale (0x82DE8810) reads 0 in the image but a static initializer
    (0x82906508) sets it to 3 x π/180, so the lean is **3°**, rolling the
    root bone about the model's z axis (post node solve 0x828025F0).
    Ported as `blend::RunLean` (2026-12-09).
- Traced: **forward and backward have hysteresis**; the gaits do not.
  The leg angle, in degrees (π/180 from 0x82A2A2A8):

  | From | To backward when | Back to forward when |
  |---|---|---|
  | forward | angle > 90 or < -155 | n/a |
  | backward | n/a | -145 < angle < 80 |
  | standing | angle > 90 or < -150 | otherwise |

- Traced: on any gait change the node fades the old gait's three
  handles out and the new one's in over 0.3 s (0x8206F93C), and sends
  the new gait's event (0x5607E14E walk, 0x84FFBF2B jog, 0x41332AA0
  run, 0xBCE34AED sprint) through its vtable +0x58. A gait clip with no
  measurable speed counts as 1, 2.5 and 5 m/s (forward step).

## What this means for the flicker

The 360's picker flips whenever its raw, unsmoothed level speed crosses
a halfway threshold, because nothing upstream smooths it. A clip
flipping every frame therefore means the proxy's per-frame level
velocity itself jitters across a threshold (or across 0.1 m/s for
standing), not that the picker is missing hysteresis. Two port
differences can produce the flips that the 360 would not:

1. The standing cut-off. The port uses 0.01 m/s; the 360 uses 0.1 m/s
   (squared 0.01). A soldier creeping at 0.01-0.1 m/s walks in the port
   but stands on the 360.
2. The speed source. The 360 uses the physics proxy's velocity minus
   the ground's. If the port feeds the picker a distance moved per tick
   (`moved` in `npc.rs`), any tick-to-tick jitter in that distance (for
   example from a blocked step or a corrected position) reaches the
   picker. The 360's input is the proxy's velocity, not its position
   change.

## Port checklist

1. Change the standing test to speed² ≤ 0.01 (0.1 m/s).
2. Feed the picker the character proxy's level velocity length (minus
   the ground's) each frame, not a position delta.
3. Keep the gait thresholds strict and unsmoothed, as now.
4. Use the forward/backward hysteresis table above when the backward
   gaits are ported.

## Measurement

Coverage: 4 functions newly cited (12 named, 2 created): 11,044 to
11,048 of 38,832 functions (28.45%).

## Still open

- What the proxy's +0x3EC and +0x160 vectors are exactly (Inferred
  above: ground velocity and wanted move).
- What the proxy's +0x184 value 1 means.

## Every function (address and name)

0x82806D00 `LocoNode_UpdateLean`, 0x828070D0 `LocoNode_SetPaces`, 0x828071A8 `LocoNode_Step`, 0x82807F70 `LocoNode_PickGait`, 0x82808018 `LocoNode_EnterForward`, 0x82808468 `LocoNode_StepForward`, 0x82809468 `LocoNode_StepBackward`, 0x82809D60 `LocoNode_StepStanding`, 0x8280C268 `HumanPhys_WantedMove`, 0x8280C2A0 `HumanPhys_GroundVelocity`, 0x8280C2D8 `HumanPhys_ModeIs1`, 0x8215E350 `Vec3_LenXZ`.
