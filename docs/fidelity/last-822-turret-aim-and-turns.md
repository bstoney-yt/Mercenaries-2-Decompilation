# Turret aim, combat end and road turn choices

This page covers the last uncited functions of 0x82200000-0x822FFFFF of
the Xbox 360 program, apart from the zlib library code at
0x8220BB80-0x8220D000, which is third-party and left uncited:

- how an AI person aims and turns a turret;
- what happens when a person's combat task ends;
- facing-direction posts;
- the turn choices a road follower has at a junction;
- one pad helper.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `last822-2026-12-02`). Aiming is in
[ai-driving.md](ai-driving.md) and [ai-planner.md](ai-planner.md); roads
in [roads.md](roads.md).

## Summary

- Traced: **aiming a turret** (`Mind_AimAndTurnTurret` 0x822B7A10).
  - The aim starts from the person's eye, raised **1.3 m**, and goes
    through `AiAct_AimAt`.
  - It posts two move entries (kinds 1 and 2) on queue 0x831BB988.
    Inferred: yaw and pitch turn inputs for the turret.
  - It returns the squared angle error, so a caller can wait until the
    turret is on target.
- Traced: **facing a direction** (`Mind_PostFacingDir` 0x822B2728).
  - It posts the normalized direction to the target, with the value
    4.0, on queue 0x8320BCF8 (`Queue8320BCF8_Post` 0x822B5380, 100
    entries of 0x18 bytes, under a lock).
  - When the person already faces within **0.785 rad (45°)**, the posted
    direction is zero (no turn).
- Traced: **combat ends** (`TaskHumanCombat_End` 0x822B33F0; Inferred
  which task from its calls). It stops firing (`FireCtl_Stop`,
  `Weapon_StopFire`), stops moving and clears flag 4 of +0x70D. When
  any stance bit (mask 0x7800) is set, it posts the animation event
  0xAB3B572B (Open: its name; Inferred: back to the normal stance).
- Traced: **turns at a junction** (`RoadFollower_TurnChoices`
  0x822B7DB8). The junction's arms are listed by turn kind: 0 straight
  on, 1 and 2 the two sides, 3 any other. Corrected 2026-12-09 (read
  again): the two sides are offered only when the gap between two of the
  follower's per-lane values (record +0x188 and +0x178 by the lane's
  number) is **4.0 or more** (0x820B7B6C), or there is no straight-on
  arm; under 4.0 only straight on is offered. A side is offered only
  when its arm carries one of the flags 0xF0000. Kind 3 is used alone
  when the follower's +0x310 is 1. Open: what the two per-lane values
  are (inferred: progress along the road).
- Traced: `Pad_Released` 0x8220D4D8 tells whether a pad button was
  released this frame (it was named before but not cited).
- The port: AI turret gunners turn at their aimer's pace and wait for
  it to reach the aim (checked 2026-12-09); facing posts have no 45° dead
  zone (the port has no facing post: its turns follow movement).

## The port today

| What | 360 | Rust |
|---|---|---|
| AI turret aim | from the eye +1.3 m; yaw and pitch inputs; squared error returned | checked 2026-12-09: AI gunners turn their aimer at its own pace and fire only once it reaches the aim within the weapon's AI margin (`combat.rs`, `Aimer::step`, `ai_turret_margin`); the aim is taken from the aimer's pivots, not the gunner's eye +1.3 m |
| Facing turn | none within 45° | not checked |
| Junction lane change | sides only when the gap is 4.0 or more, or no straight arm | not ported (the port's road driver picks no junction arm by kind) |

## Port checklist

1. Aim AI turrets from eye height +1.3 m, turning by inputs, and let
   callers wait on the squared angle error.
2. Skip a facing turn when the person already faces within 45°.
3. When a combat task ends, stop firing and moving, and post the stance
   reset event when the person is in a stance.

## Measurement

Coverage: 6 functions newly cited (5 named, tag `last822-2026-12-02`;
`Pad_Released` was already named): 8,006 to 8,012 of 38,832 functions
(20.62% to 20.63%). With this page, every function of
0x82200000-0x822FFFFF except the zlib code is cited.

For the port: put an AI gunner on a turret, move a target 90° to one
side, and log the time to bring the error under 0.01 (360: turns through
inputs, not at once).

## Still open

- Animation event 0xAB3B572B.
- The two move kinds on queue 0x831BB988 (Inferred: yaw and pitch).
