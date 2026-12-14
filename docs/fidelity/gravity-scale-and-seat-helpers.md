# Thrown items' fall, exit slides and seat helpers

This page covers the uncited functions of 0x82298000-0x8229FFFF of the
Xbox 360 program. It is a mixed block:

- the per-frame force that makes **thrown items** (grenades, C4) fall
  harder;
- the **impact queue**'s post;
- the ticks for **exit slides** and a sibling table;
- **seat helpers**: whether a seat can be taken, a turret check, a
  claim with a 10% margin;
- table add/remove plumbing.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `gscale-2026-12-02`). Exit slides are in
[save-slots.md](save-slots.md); gravity values in
[physics-frame.md](physics-frame.md).

## Summary

- Traced: **thrown items fall harder** (`GravityScale_ApplyForces`
  0x82299110).
  - Each frame with a time step above 0, every object in the
    `RuntimeProjectileThrown` table (0x83656410, registered by
    `Type_RuntimeProjectileThrown`) that has a physics body
    gets an upward force of **mass × 9.8 × (1 − s)**. The mass comes
    from the body's virtual +0x60, and the force is applied through
    virtual +8.
  - s is filled when a thrown weapon fires (`Weapon_Fire` 0x82284678, at
    0x82284B20). It is the `WeaponThrown` record's `GravityScale`
    (+0x2C, default **2.0**, [kit.md](kit.md)).
  - With s = 2 the force points down: 9.8 m/s² on top of the world's
    pull. A grenade with the default scale falls at about **18.8 m/s²**
    (9.0 + 9.8, taking the world's 9.0 from
    [physics-frame.md](physics-frame.md)).
  - `PhysicsPropertyGravityScaler` on props is a different table and is
    not this force.
- Traced: **impact queue post** (`ImpactQueue_Post` 0x82299248). It
  copies a 0x5C-byte impact (`ImpactEvent_Copy`) into the queue at
  0x83175048, up to **1,024** entries, under a busy flag. Each entry
  takes the current reader mask, and the per-reader counts are bumped
  ([weapon-system-and-event-queues.md](weapon-system-and-event-queues.md)).
- Traced: **exit slides** (`ExitSlide_TickAll` 0x8229BEC8). It steps
  every slide in table 0x83656D1C (`ExitSlide_Step`, 2.25 m/s,
  [save-slots.md](save-slots.md)) and removes the finished ones in a
  second pass, telling the network layer of each when replication is
  on. `ExitSearch_GetOrCreate` 0x8229BE18 gives a person's exit search
  record (table 0x83656D50), making it with its eight times set 2.5 s
  in the past. `Table6CD0_TickAll` 0x8229FC60 does the same for table
  0x83656CD0 with step 0x8229FDE8 (Open: what it holds).
- Traced: **can a seat be taken** (`Seat_CanTake` 0x8229CD70).
  - A taken seat says no, unless the caller forces it.
  - With no person given, the answer is whether there is a seat.
  - Otherwise a person's own allow flag decides: the byte in component
    0x83658450, else bit 19 of component 0x83653E8C.
  - When neither allows it and the vehicle has a driver
    (0x8229C958) who is not this person, 0x824675F0 decides. Inferred:
    whether the driver is a friend.
- Traced: **turrets not aimed** (`Seats_AnyTurretUnaligned` 0x8229B2A8).
  - This runs only in game mode 3 (component 0x836571D4, virtual
    +0xE0).
  - For each seat of a vehicle, it reads the person's turret record
    (store 0x83656A90). The turret counts as manned by them when one of
    their links points at the record's +0x50 or +0x54.
  - It says yes as soon as a turret is not aimed (`Turret_IsAligned`,
    [turrets-and-lights.md](turrets-and-lights.md)).
- Traced: **a claim with a margin** (`Claim_Allows` 0x8229EB00). An
  object's claim record (store 0x83656DB4: owner, value) allows another
  claimant when there is no record, when the claimant is the owner, or
  when their value is at least **1.1 ×** the record's.
- Traced: `Hib_WakeIfPeerAwake` 0x8229EE60 wakes one object
  (`Hib_RequestWake`) when another is awake (hibernation flags 0xC in
  table 0x8365808C) and it is not.
- Traced: `Controlled_ComparePriority` 0x8229F388 compares two
  objects' controlled records (store 0x83657FA8) by +0x20 and returns
  −1, 0 or 1.
- The port: a soldier's grenade throw (`combat.rs` `npc_throw`) aims
  its lob with 9.81 m/s², not with the thrown item's 18.8.

## Helpers (recovered code)

- `RiderRelease_Register` 0x82299870 and `RiderRelease_Unregister`
  0x822998D8 add `Rider_Release` to a callback list (0x82DBBAF0) once,
  or take it out.
- `System_UnsubscribeSixQueues` 0x822997E8 drops a system's reader bits
  from six queues (0x831C2498, 0x8323F3C8, deaths 0x831B21C0,
  0x831B81D0, 0x831BA408, 0x83226AE8).
- Replicated table add and remove (`CompTable[I-L]_*`,
  `ExitSearch_AddReplicated` 0x8229F1B8), `CachedRecord_RefreshD`
  0x82299318, `Link_RecordOf_2` 0x8229F1B0 (named earlier), and two
  deleting destructors (`StoreBase_DeletingDtorA` 0x822995F8,
  `SystemBase_DeletingDtorB` 0x82299640).

## The port today

| What | 360 | Rust |
|---|---|---|
| Thrown items' fall | world pull + 9.8 × (s − 1); s = `GravityScale`, 2.0 by default | 9.81 |
| Impact queue | 1,024 entries of 0x5C bytes | not checked |
| Claim margin | another claimant needs 1.1 × the value | not checked |

## Port checklist

1. Give a thrown item the world's pull plus 9.8 × (`GravityScale` − 1)
   (18.8 m/s² at the default 2.0), in flight and in the lob a thrower
   aims.
2. Let a claimant take an object from its owner only with 1.1 × the
   owner's value.

## Measurement

Coverage: 24 functions newly cited (tag `gscale-2026-12-02`; 24 newly
named, `ExitSlide_TickAll` among them, which was already cited, and
`Link_RecordOf_2`, named earlier): 7,908 to 7,932 of 38,832 functions
(20.36% to 20.43%).

For the port: drop a grenade from 20 m and time its fall (360: about
1.46 s at 18.8 m/s²; at 9.81 m/s² it would take about 2.0 s).

## Still open

- Whether thrown items take the world's 9.0 or another base pull.
- Table 0x83656CD0 and its step 0x8229FDE8.
- Game mode 3 and what 0x824675F0 asks of a driver.
