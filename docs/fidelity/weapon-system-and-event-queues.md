# The weapon system's queues, owners and the event queue family

This page covers the uncited functions of 0x82280000-0x82287FFF of the
Xbox 360 program:

- the **weapon system** (`PgWeaponSystem`): the fourteen event queues it
  reads, its per-frame gun loop, and the weapon state setters (aim,
  holder, owner);
- the **owner guid** that thrown objects and projectiles carry, and how
  it spreads to linked objects;
- the read, remove and compact functions of seven more **event
  queues**, the same design as the queues in
  [ui-renderer-and-event-readers.md](ui-renderer-and-event-readers.md);
- small component store helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `weapsys-2026-12-02`). The fire cycle is in
[weapons.md](weapons.md); designators and ordnance in
[support-strikes.md](support-strikes.md); the event kinds scripts see in
[script-events.md](script-events.md).

## Summary

- Traced: the weapon system subscribes to **14 queues** at start-up
  (`WeaponSystem_Subscribe` 0x822820D0) and leaves them at shut-down
  (`WeaponSystem_Unsubscribe` 0x82282358):

  | Queue | What (from other pages) |
  |---|---|
  | 0x83175048 | impacts |
  | 0x8318C480 | contacts (damage) |
  | 0x831B6258 | Open |
  | 0x83209A20 | animation events |
  | 0x832621F0 | Open |
  | 0x831AD128 | ordnance detonate messages (32 readers) |
  | 0x8320C6F0 | collision effects |
  | 0x83226AE8 | human state transitions |
  | 0x83235520 | Open |
  | 0x831C2498 | object events (in seat) |
  | 0x83269628 | weapon events |
  | 0x8322E648 | Open |
  | 0x8322DA60 | physics events |
  | 0x83232DB0 | model state machine messages |

- Traced: each frame the system steps **every weapon state** in store
  0x83656194 through `Gun_Update` (`WeaponSystem_UpdateGuns`
  0x82282460).
- Traced: **putting a weapon away** (`Weapon_PutAway` 0x82282B48)
  clears its flags by kind. A thrown weapon also sends its held object
  (+0x1C) to the removal queue. Any firing (+0x20) is stopped, and the
  holder's held item is cleared.
- Traced: a weapon is **ready to reload** (`Weapon_ReadyToReload`
  0x82282E98) when its clip is empty (+0x30 = 0), its cooldown (+0x2C)
  is 0 or less, flag 0x80 of +0x32 is clear and 0x8227F600 says no.
  Inferred: the reload start test.
- Traced: **who owns a shot**. `Object_OwnerGuid` 0x822861C0 gives the
  weapon state's holder (+0x18), or else the object's `RuntimeOwnerGuid`
  (store 0x83656720). Setting a holder (`WeaponState_SetHolder`
  0x82285FE0) on an object with no weapon state writes its
  `RuntimeOwnerGuid` instead. `Weapon_SetHolderCoupled` 0x82286078 also
  sets the holder of every weapon linked to the same parent (link table
  0x83656008, chain 0x836533BC). `OwnerGuid_SetLinked` 0x82282DA0 gives
  an object's owner to everything linked below it.
- Traced: the **aim setters**. `WeaponState_SetAimPoint` 0x82285EE0
  writes the aim point (+0) and flags a change (bit 0x04 of +0x26).
  `WeaponState_SetAimDir` 0x82285E20 sets the point to the fixed origin
  0x82E806A0 and writes the direction (+0xC).
- Traced: **contacts are buffered** (`ContactQueue_PostDeferred`
  0x82287C70). Up to **512** wait in a ring of 64-byte records
  (0x836322C8). Past that, a contact goes to the contact queue at once.
- Traced: the queue caps: 0x831A6CF0 and 0x832621F0 hold **1,024**
  entries (24 and 28 bytes), 0x8326DF40 holds **128** (16 bytes). A
  push while the queue is being read, or when it is full, is dropped.
- The port: its weapons and damage call each other directly; it has no
  queues of this kind, no deferred contacts and no owner guid spread to
  linked objects.

## The event queue family (recovered code)

Each queue keeps a count, a byte (or word for 32 readers) of reader
bits, a pending count per reader, the entries and one reader byte per
entry. Traced, for every queue here:

- **Push** copies the entry, marks it for every reader and adds one to
  each reader's pending count (`Queue831A6CF0_Push` 0x822863C0,
  `Queue832621F0_Push` 0x82286F60, `Queue8326DF40_Push` 0x82287208).
- **Read** copies the entries a reader has not seen, up to the room the
  caller gives, clears that reader's bit and lowers its count; an entry
  nobody still needs triggers compaction (`Queue831B6258_Read`
  0x822866C0, `CollisionFxQueue_Read` 0x822868F0 under a lock,
  `Queue83235520_Read` 0x82286BA8, `Queue832621F0_Read` 0x82286DE0).
- **Add / remove reader** takes the lowest free bit, or clears a reader's
  bits on all entries (`ContactQueue_AddReader` 0x82286288,
  `ContactQueue_RemoveReader` 0x822862E0,
  `OrdnanceMsgQueue_RemoveReader` 0x822865E8,
  `Queue831B6258_RemoveReader` 0x82286810,
  `CollisionFxQueue_AddReader` 0x82286A70,
  `CollisionFxQueue_RemoveReader` 0x82286AC8,
  `Queue83235520_RemoveReader` 0x82286D00,
  `Queue832621F0_RemoveReader` 0x82287030).
- **Compact** keeps entries some reader still wants, in order
  (`ContactQueue_Compact` 0x82287600, `OrdnanceMsgQueue_Compact`
  0x82287690, `Queue831B6258_Compact` 0x82287728,
  `CollisionFxQueue_Compact` 0x822877A8, `Queue83235520_Compact`
  0x82287838, `Queue832621F0_Compact` 0x822878C0).

Entry sizes: contacts 64 bytes, ordnance messages 16, 0x831B6258 8,
collision effects 0x50, 0x83235520 12 (128 per read), 0x832621F0 28.

## Helpers (recovered code)

- `Object_PartBoneName` 0x82282C00: for a hit on part n of an object
  (store 0x836568D0), the bone name of the ragdoll body driving it
  (`Ragdoll_DrivingBoneName`).
- `CompHandle_Refresh` 0x822872C0 and `CompHandle_RefreshB` 0x82287968
  re-find a cached component when its store's version (+0x48) changed.
- `CompStore_InsertTracked` 0x822874C8, `CompStore_InsertTrackedB`
  0x82287598 and `CompStore_RemoveTracked` 0x82287530 change a store
  and bump its version (debug log when 0x82B7524B is set).
- `CompStore_IterBeginThunk` 0x82287420, `CompIter_CurrentThunk`
  0x82287458 and `CompIter_Release` 0x82281CC8 wrap the store iterator.
- `Object_WorldPositionOrZero` 0x82287BF0: the object's position, or 0.
- `WeaponSystem_DeletingDtor` 0x82282088 returns to the shared system
  base (`SystemBase_DeletingDtor` 0x8224BE60, vtable 0x820D2414).

## The port today

| What | 360 | Rust |
|---|---|---|
| Shot owner | weapon holder, else `RuntimeOwnerGuid`; spread to linked objects | owner kept on the projectile only |
| Coupled weapons | one holder set for all weapons on a parent | not done |
| Putting away a thrown weapon | its held object removed | not checked |
| Contacts | buffered, 512 at most, then posted at once | applied directly |
| Queue caps | 1,024 / 128 entries; pushes dropped when full | none |

## Port checklist

1. Answer "who fired this" as the weapon's holder, else the object's
   owner guid; give an object's owner to everything linked below it.
2. When a weapon's holder changes, set the same holder on every weapon
   coupled to the same parent.
3. Putting away a thrown weapon removes the held object.
4. Reload may start only with an empty clip and the cooldown at 0.

## Measurement

Coverage: 44 functions newly cited (all named, tag
`weapsys-2026-12-02`): 7,674 to 7,718 of 38,832 functions (19.76% to
19.88%).

For the port: kill a soldier with a grenade thrown from a coupled
launcher and check whose kill it counts (360: the thrower's).

## Still open

- What queues 0x831B6258, 0x832621F0, 0x83235520, 0x8322E648,
  0x831A6CF0 and 0x8326DF40 carry.
- What 0x8227F600 tests before a reload.
