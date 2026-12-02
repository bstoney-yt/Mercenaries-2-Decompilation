# Physics glue: actors, parts, shapes and Havok's messages

This page covers 0x82168000-0x82171C00 of the Xbox 360 program: the
game's layer over Havok that every physical object uses.

- the **physics actor** (`PhysActor`): adding it to the world, waking
  and suspending it, its parts and their keys, its attachments;
- **shape helpers**: transforms through a shape tree, list shapes,
  volumes, material masks;
- **contact listeners**: which bodies report contacts;
- **hit collectors and filters** for rays and sweeps;
- **motors**, a sine table, and the **Havok error reporter**.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `physglue-2026-12-02`). Much of this block is VMX vector
code that does not decompile; those functions are named by their callers
and marked as such in the database.

The port uses Rapier, not Havok, so most of this block has nothing to
port. What follows records the rules that do matter to the game's
behaviour.

## Summary

- Traced: an actor's **parts** are found by a three-part key (two 16-bit
  words and a byte); FFFF FFFF 0 means the whole actor
  (`PhysActor_FindPart` 0x8216ED50). A part flagged disabled (bit 10 of
  its body's flags) gives no user data (`PhysActor_PartUserData`
  0x8216F090).
- Traced: a body **reports contacts** when its kind is 0x13 or its flag
  bit 10 is set, checked up through its parents
  (`Body_ReportsContacts` 0x8216D108, `Body_TreeReportsContacts`
  0x8216D1F8). Only such bodies get a contact listener
  (`Body_AddContactListener` 0x8216D2D0).
- Traced: a constraint is added to the world only once both its bodies
  are in it (`PhysWorld_AddConstraint` 0x821683F8). The grapple's rope
  uses this ([grapple.md](grapple.md)).
- Traced: a ray hit collector takes up to **64** filters
  (`RayCollector_Init` 0x82168828, `HitFilter_Init` 0x82168C10).
- Traced: Havok's messages go through the game's reporter, tagged
  Report, Warning, Assert or Error, as `file(line): [0x%x] text`
  (`ErrorReporter_Message` 0x82169210, `ErrorReporter_Format`
  0x82169338). A message id can be switched off
  (`ErrorReporter_IsDisabled` 0x82169000).

## The physics actor (recovered code)

- `PhysActor_AddToWorld` 0x8216DC00 and `PhysActor_RemoveFromWorld`
  0x8216DAC0 put the actor in and out of the world's lists and its
  listeners. `PhysActor_EnsureInWorld` 0x8216F3B0 and
  `PhysActor_UpdateInWorldFlag` 0x8216F468 keep its "in the world" flag
  (+0x64) true to the body.
- `PhysActor_Activate` 0x8216F4E0 wakes its body, `PhysActor_Suspend`
  0x8216F588 takes it out of the simulation, `PhysActor_Deactivate`
  0x8216F318 puts it to sleep. `PhysActor_IsSleeping` 0x82170868 asks.
- `PhysActor_SetOwner` 0x8216DF68 records the owning object and tags the
  bodies with it, so a hit finds its object.
- `PhysActor_SyncFromObject` 0x8216EA10 moves a keyframed body to its
  object's transform.
- `PhysActor_FindPart` 0x8216ED50, `PhysActor_PartMaterial` 0x8216EE88,
  `PhysActor_PartKeyOf` 0x8216EFC8 and `PhysActor_PartByBit` 0x8216ECF8
  look up parts.
- `PhysActor_ClearAttachments` 0x8216F630 and
  `PhysActor_RemoveAttachment` 0x8216F680 manage what is attached.
- The velocity getters and setters (0x8216F810, 0x8216F8D0, 0x8216F920,
  0x8216FA88, 0x8216FB60) and `PhysActor_CheckDrift` 0x8216FD90 are VMX
  code.

## Shapes (recovered code)

- `Shape_LocalTransform` 0x82169670 walks a shape's parents to give its
  transform; `Shape_WrapTransformed` 0x821699A8 wraps a shape in a
  transform shape unless its transform is the identity.
- `ShapeList_Build` 0x8216A0A8 builds a list shape; `Shape_Volume`
  0x8216D388 sums the parts' volumes; `Shape_MaterialMask` 0x8216C428
  collects which material kinds (bits 5-8 of each part's material) a
  shape uses; `Shape_ClosestPointMasked` 0x8216CAD0 finds the closest
  point among the parts a mask allows.

## Motors and small helpers (recovered code)

- Motors have modes 0 and 3 (`Motor_SetMode0` 0x821715B0,
  `Motor_SetMode3` 0x82171528, `Motor_Reset` 0x82171728, `Motor_Stop`
  0x82171760); `Motor_Step` 0x821717C0 steps one (VMX code).
- `SinTable` 0x821719D0 reads sine from an 8,192-entry table.
- `Acos_Safe` 0x821710F8 clamps to [-1, 1]; `Quat_Angle` 0x821710C0 is
  twice the arc cosine of a quaternion's w; `Vec3_HasNaN` 0x82171018.

## The port today

| What | 360 | Rust |
|---|---|---|
| Physics engine | Havok behind `PhysActor` | Rapier (`m2-engine` `physics.rs`) |
| Part keys | two words and a byte; FFFF FFFF 0 is the whole actor | per-collider handles |
| Contact reporting | only bodies of kind 0x13 or with flag bit 10 | Rapier's contact events where enabled |
| Constraints | added once both bodies are in the world | joints added at once |

## Port checklist

1. When the port adds contact events, enable them only for the bodies
   the 360 has report contacts (kind 0x13 or flag bit 10), so that the
   same objects make impact sounds and effects.
2. No other item: the rest is engine plumbing that Rapier replaces.

## Measurement

Coverage: 110 functions named (tag `physglue-2026-12-02`), all new:
6,428 to 6,538 of 38,832 functions (16.55% to 16.84%).

## Still open

- Which body kinds carry flag bit 10, and what kind 0x13 is.
- The VMX functions (velocities, drift check, motor step).
