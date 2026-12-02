# Weapon mounts and inventory moves

This page covers the uncited functions of 0x82288000-0x8228FFFF of the
Xbox 360 program. Most of them are the steps a person's carried weapons
go through:

- **pickup** (a weapon joins the person's list);
- **equip** (into the hand);
- **stow** (onto a mount on the body);
- **drop** (off the list).

It also covers the **mount** a weapon hangs on, the reader for the
**magazine clip events**, and a few queue and table helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `weapmount-2026-12-02`). The inventory record and slots
are in [kit.md](kit.md); the weapon system's queues in
[weapon-system-and-event-queues.md](weapon-system-and-event-queues.md).

## Summary

- Traced: **four weapon events**. Each move posts a message on the
  weapon queue 0x83269628 (the same queue as the fired message), with
  the weapon and the person. The event names were found by hashing
  words (m2-assets `name_hash`):

  | Move | Function | Event | Also |
  |---|---|---|---|
  | Pickup | `Weapon_AddToHolder` 0x8228DF50 | `Pickup` (0x8602E37D) | the weapon's holder is set, its physics body is told (virtual +0x20; Inferred: made kinematic), and it joins the person's weapon list (store 0x83656B58) with only the low 3 bits of its flags kept |
  | Equip | `Weapon_Equip` 0x8228DCF8 | `Equip` (0x78B68F3B) | holder set; list flag 0x80 (in the hand) set; moved to its hand mount when asked |
  | Stow | `Weapon_Stow` 0x8228DBC0 | `Stow` (0xD8DB0AFE) | flag 0x80 cleared; moved to a free stow mount |
  | Drop | `Weapon_Detach` 0x8228DE00 | `Drop` (0xB59DFC52) | holder cleared; removed from the weapon list and from the attachment store 0x83656008 |

  `Pickup` is also the event `Pickup_VehicleTake` posts
  ([kit.md](kit.md)); the hash is the `Pickup` component's name.
- Traced: **some weapons go away when put down**.
  - A stow drops the weapon instead when its list flags have 0x40 set
    and 0x20 clear, or both 0x20 and 0x10 set.
  - A drop of a slot 1 (secondary) weapon with list flag 0x40 hands
    the weapon to the removal queue 0x8357F9B8 (see [death.md](death.md)).
  - `Inventory_DiscardWeapon` 0x8228EFF8 always does both: drop, then
    the removal queue.
  - Open: what flags 0x10, 0x20 and 0x40 mean (Inferred: 0x40 is a
    weapon given for a moment, such as one picked up from the ground).
- Traced: **where a carried weapon hangs** (`Weapon_AttachToMount`
  0x8228D998).
  - When stowing, the weapon looks for a **free mount** among its own
    mount records (table 0x83652CB4, a hardpoint name at +8):
    - one that no other attachment of the person already uses;
    - that the person's model has (0x8241E478 finds the hardpoint).
    - `WeaponMount_FindNamedFree` 0x8228D4F8 wants the one the weapon
      already had. `WeaponMount_FindFree` 0x8228D6D8 takes any free one.
  - Otherwise it uses its slot record's hand mount (table 0x83652C80,
    +0x0C and +0x10).
  - The hardpoint's transform becomes the attachment's offset in store
    0x83656008, and the list entry keeps the mount (+4).
  - A weapon with nowhere to hang (no mount found) is attached at the
    person's origin.
- Traced: **the inventory moves**.
  - Give a primary (`Inventory_GivePrimary` 0x8228E6E0) or secondary
    (`Inventory_GiveSecondary` 0x8228EA20): a weapon not yet carried is
    picked up and stowed, then made the one in use when asked. One
    already carried is only switched when its in-hand flag differs from
    the ask.
  - `Inventory_SetPrimary` 0x8228E650 stows the current primary (0x8228E250)
    and equips the new one. `Inventory_EquipPrimary` 0x8228E438 keeps
    the old one as the stowed primary (+0x0C) and clears hand flag 0x20.
  - `Inventory_RemoveWeapon` 0x8228EEF8 clears the weapon from every
    inventory word it sits in (+0x00, +0x0C, +0x04, +0x10, +0x14, +0x20).
    It then sends the weapon `weapondestroymag` (0x08E6C18E) through
    `Weapon_OnAnimEvent` and drops it.
- Traced: **magazine clip events** (`Weapon_DrainMagEvents` 0x8228AD38).
  - The handler reads up to 512 clip events from the model queue
    0x83232DB0.
  - It keeps only the five magazine events: `weaponcreatemag`,
    `weapondestroymag`, `weaponshowmag` (0x019FE797), `weaponhidemag`
    (0x4747C0BE) and `weaponejectmag` (0x23A0D739). The last three
    hashes are newly matched to these names.
  - For each person it collects the parts the events name, at most 64
    weapons (store 0x83656194) among the person's attachments.
  - It lets go of the model of each weapon whose part matches
    (`Weapon_ReleaseModel`).
  - Open: the skipped part kind 0xACB51200.
- Traced: **AiBehavior bit 0x40 is `NoHorn`** (0xE944802F, found by
  hashing; the schema lists `NoHorns` among the AI limits, [kit.md](kit.md)).
  This updates
  [ai-behaviour-flags-and-actions.md](ai-behaviour-flags-and-actions.md).
- The port: `m2-game` already reports `Equip`, `Stow` and `Drop` for
  the scripts' `WeaponEvent`, but no `Pickup`. It has no stow mounts
  (carried weapons are not hung on hardpoints) and does not send
  dropped temporary weapons to removal.

## Helpers (recovered code)

- `ContactQueue_ReadForBit` 0x8228CD60 reads one reader's contacts (64-byte
  entries) under a lock. It clears the reader's bit on each entry it
  takes, compacts the queue when an entry is no longer wanted
  (`ContactQueue_Compact`), and lowers the reader's count.
- Replicated component tables:
  - `CompTableA_AddReplicated` 0x8228CFF8 and `CompTableB_AddReplicated`
    0x8228D1A0 add a record. When the count changed, they bump the
    table's version (+0x48) and tell the network layer if replication
    is on (byte 0x82B7524B).
  - Four `Comp*_RemoveReplicated` functions remove a record the same way.
  - `CompStore_GetKeyed` 0x8228D060 finds a keyed record.
- `World_FindTaggedWithin20m` 0x822881C8 walks a neighbour list
  (0x82151F08) for the first object other than two given ones that has
  component 0x836535B0 and lies within **20 m**. Open: which component.
- `Object_RemoveViaDeathQueue` 0x82289580 posts an object to the death
  queue 0x831AD128 unless its record (component 0x83656344) has flag
  0x400000 at +0x9C.
- `Linked_RayClipShapes` 0x8228BCA0 clips a ray against the shapes of
  up to 16 objects linked to one, shortening it at each hit.
- `Trace16_Push` 0x8228CED8 adds a 16-byte record with a tag to a log of
  up to 16,384 entries and counts the tag's set bits. Inferred: a debug
  trace.
- `Controlled_Get45C` 0x8228F3E8 reads +0x45C of the controlled record
  (store 0x83657FA8) when its count (+0x458) is above 0. Open.

## The port today

| What | 360 | Rust |
|---|---|---|
| Weapon events | `Pickup`, `Equip`, `Stow`, `Drop` | `Equip`, `Stow`, `Drop` |
| Stowed weapons | hung on a free mount hardpoint of the weapon's | not hung |
| Temporary weapons (flag 0x40) | removed when stowed or dropped | kept |
| `NoHorn` | AiBehavior bit 0x40 | not read |

## Port checklist

1. Post a `Pickup` weapon event when a weapon joins a person's list.
2. Hang a stowed weapon on the first of its mount hardpoints that the
   person's model has and no other attachment uses. Keep the one it
   had before when that is still free.
3. Read `NoHorn` with the other `AiBehavior` switches.

## Measurement

Coverage: 28 functions newly cited (all named, tag
`weapmount-2026-12-02`): 7,826 to 7,854 of 38,832 functions (20.15% to
20.23%). Names found by hashing: four weapon events, three magazine
events, one AiBehavior bit (14 of 15 now named).

For the port: count the `WeaponEvent` events a script sees when the
player picks up a rifle (360: `Pickup`, then `Stow` or `Equip`).

## Still open

- Weapon list flags 0x10, 0x20 and 0x40.
- The mount table 0x83652CB4's other fields.
- Component 0x836535B0 and part kind 0xACB51200.
