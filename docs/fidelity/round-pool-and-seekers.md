# The round pool's trim, homing seekers and weapon hand-over

This page covers the uncited functions of 0x82290000-0x82297FFF of the
Xbox 360 program:

- the **round pool**: what revives a pooled round, and the trim that
  removes old rounds when the pool runs full;
- a second **homing** loop for seekers that are not the player's
  launcher: which targets they can see and how they switch;
- more **inventory** moves: putting a weapon in the hand, hanging it
  back or throwing it away, and the hand state;
- transform and ray helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `rndpool-2026-12-02`). The round pool's spawn is in
[weapons.md](weapons.md); the player's homing lock in `m2-game`
`mission/homing.rs`; carried weapons in
[weapon-mounts-and-inventory.md](weapon-mounts-and-inventory.md).

## Summary

- Traced: **the round pool** (0x82F12E18, up to 80 entries of 16 bytes:
  the round's object, its model and a flags word with an age). This
  answers the open question in [death.md](death.md): this is the list
  `World_ClearRemovalList` empties.
  - Flag 0x8000 marks a round **parked** in the pool. 0x4000 means it
    has a model, 0x1000 asks for the model to be shown and 0x2000 for it
    to be hidden.
  - `RoundPool_Revive` 0x82297878 takes a parked round for reuse. It
    clears the park flag, sets the age to 0, finds its model again when
    it has none, and asks for it to be shown. A round that is not
    parked is refused.
  - `RoundPool_Tick` 0x822979A8 shows or hides models as asked. It ages
    every round in use by 1 per tick, up to 65,534.
  - **Trim**: when the pool holds more than **50** rounds, the last one
    found in use for more than **200** ticks is removed in that tick.
    Its model goes back to the model pool, the last entry takes its
    place, and the object goes to the removal queue 0x8357F9B8. The
    first entry (index 0) is never picked.
- Traced: **homing seekers** (`Homing_UpdateSeekerTargets` 0x82294878).
  This is the loop for seekers other than the player's launcher (that
  one is 0x82294318).
  - `Homing_CollectSeekers` 0x82294058 lists up to **50** seekers. For
    each kind it keeps the lowest threshold: kind 1 (+4 of the seeker's
    record) and kind 2.
  - `Homing_CollectTargets` 0x822941C0 lists up to **100** targets
    whose value +0x24 reaches the kind 1 threshold or whose value +0x28
    reaches the kind 2 threshold. It refreshes each target's box
    (`HomingTarget_RefreshBox` 0x82295050, from the physics body's
    bounds or the model's). Inferred: two kinds of signature (for
    example heat and radar).
  - For each seeker, the **range** is the seeker's component 0x83655734
    value for its kind (first or second float). It is at least
    **2 ×** the seeker record's +4.
  - **Switching targets**: when the best candidate (0x82295638) is new,
    a timer starts at the record's +0x10 divided by the range. The
    candidate becomes the target only when the timer runs out while it
    stays best. Then the timer is set to the largest float and the
    candidate is cleared.
  - The lock test is the lock box test 0x822938C0 (cited in
    [coverage.md](../coverage.md)). With no time step it is skipped and
    the lock is cleared.
- Traced: **putting a weapon in the hand** (`Weapon_AttachInHand`
  0x82291020).
  - **Slot 0 (primary)**: a different primary in use loses its mount
    and in-hand flag, is hung back (`Weapon_RestowOrDiscard`), and
    becomes the stowed primary (+0x0C).
  - **Slot 1 (secondary)**: the old secondary is kept at +0x10. When
    the new weapon has list flag **0x40**, it is kept at +0x14 instead.
  - The weapon is hung on its slot's hand hardpoint (slot record +0x0C,
    mount +0x10), its body told (virtual +0x20), its holder set, and
    `Equip` posted.
  - Traced (2026-12-09): only `Weapon_GiveTemporary` (0x82290898) sets
    list flag 0x40. It makes a weapon from a template at the person, sets
    0x40 (and 0x20 when asked), and puts it in the hand. Its callers are
    `Airstrike.EquipDesignator` (0x823156E0), the inventory event handler
    0x82280FF8, and a network reader (0x824A1130). So the weapons that
    carry 0x40 are the ones the game hands over for a moment, the air
    strike designators among them. The port already treats a designator
    as a mode that leaves her weapons alone, which has the same effect.
- Traced: **hanging back or throwing away**
  (`Weapon_RestowOrDiscard` 0x82290E90).
  - A weapon with flag 0x40 and without 0x20 is discarded
    (`Inventory_DiscardWeapon`).
  - Any other weapon is hung on its named free mount, else any free
    mount, else at the person's origin.
- Traced: **hand state** (`Inventory_SetHandState` 0x822906E0) sets
  +0x28 (0, 1 or 2) and shows or hides each mounted weapon through
  0x8227F508 (`weaponshowprimary` / `weaponhideprimary`,
  [animation-events.md](animation-events.md)).
  - State 1 shows them all.
  - State 2 hides primaries other than the one in use.
  - The weapons it hides also have their fire state reset
    (`Weapon_Reset`).
- The port: rounds are not pooled (no 50-round, 200-tick trim). Homing
  in the port is the player's launcher and the soldiers' locks on her
  vehicle, without the seeker threshold lists or the switch timer.

## Helpers (recovered code)

- `Map_PointInBoundsAndZones` 0x82295BD0: a point inside the map's
  bounds (0x836321FC) and, given a radius, touching one of four enabled
  zones (table 0x83632240, flags 0x83632270).
- `Ray_ClipActorAndLinked` 0x822966E8: a ray swept against a physics
  actor, then against the other shapes of the same body and the objects
  linked to it (`Linked_RayClipShapes`). It stops once the hit fraction
  is under 0.0001.
- `Queue831B6258_Post` 0x82295AE0 adds to the 500-entry queue of
  [weapon-system-and-event-queues.md](weapon-system-and-event-queues.md).
- Object transforms (`ObjXform_SetPacked` 0x82296328,
  `ObjXform_GetBoth` 0x822964D8, `ObjXform_SetPrev` 0x82296588,
  `ObjXform_GetPrev` 0x822965F0). An object with flag 0x10000000 at
  +0x9C keeps its current transform in a separate record (0x82299318);
  others keep both in the object.
- `Box_PointDistSq` 0x82291578: squared distance from a point to a box.
- Five replicated table add/remove functions (`CompTable[E-H]_*`), three
  cached record lookups (`CachedRecord_Refresh[A-C]`) and
  `StoreIter_Valid` 0x822959E8.

## The port today

| What | 360 | Rust |
|---|---|---|
| Round pool trim | over 50 rounds: one in use over 200 ticks removed per tick | no pool |
| Seeker targets | lowest threshold per kind; 50 seekers, 100 targets | not checked |
| Target switch | a new best waits `+0x10 / range` before it is taken | not checked |
| Temporary secondary | flag 0x40: old secondary kept at +0x14 | checked 2026-12-09: designators are a separate mode in the port; her secondary is never replaced |

## Port checklist

1. When more than 50 rounds are alive, remove one that has lived over
   200 ticks each tick.
2. A seeker switches to a new best target only after it has stayed best
   for its record's +0x10 divided by its range.
3. A weapon given with flag 0x40 keeps the secondary it replaced, and is
   thrown away rather than stowed.

## Measurement

Coverage: 26 functions newly cited (all named, tag `rndpool-2026-12-02`):
7,882 to 7,908 of 38,832 functions (20.30% to 20.36%).

For the port: fire a minigun for 10 s and count the rounds alive each
second (360: never more than 50 for long once rounds pass 200 ticks).

## Still open

- Whether the pool's tick is a frame or a physics step.
- The seeker record's fields (+4, +0x0C, +0x10) and component
  0x83655734's two values.
- The four zones at 0x83632240.
