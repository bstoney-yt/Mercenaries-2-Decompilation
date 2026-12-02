# Component tables: typed inserts, erases and keyed destructors

This page covers the uncited functions of 0x823D0000-0x823D7FFF of the
Xbox 360 program. All of them belong to the object component tables of
[components.md](components.md). That page named each table's virtual
methods; this one names the small typed functions those methods jump to.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `compins-2026-12-02`).

## Summary

- Traced: **typed inserts** (149 functions, `CompTable_<Name>_Insert`,
  from 0x823D39B0).
  - Each is called from three places only: the table's loader
    (`Comp_Load_<Name>`), its slow reader (`Comp_ReadSlow_<Name>`) and
    its `Set` method.
  - It adds the record to the table's store (+0x18) and, only when the
    store's count (+0x1C) changed, adds one to the table's change count
    (+0x48) and, when the mask byte 0x82B7524B is set, sets the table's bit
    in the object's component mask (0x823F7CF8).
  - So a record set twice for the same object counts once.
- Traced: **typed erases** (25 functions, `CompTable_<Name>_Erase`). Each
  takes the record out of the store, adds one to the change count, and
  clears the mask bit (0x823F7E08). Only 25 tables have one, mostly run-time
  (`Runtime*`, `Rt*`, `PhysicsActor*`) tables:
  `TerrainObject`, `RuntimeAlternatingFire`, `RuntimeVelocity`, `RuntimeSoundRuinKey`, `RuntimeSoundEffect`, `RuntimeSoundAmbience`, `RuntimeMusicRegion`, `RuntimeOwnerGuid`, `RuntimeIgnitor`, `RuntimeLayerId`, `RuntimeHomingWeapon`, `RuntimeLaserDesignator`, `RuntimeMassiveSubscriber`, `PhysicsActorWinch`, `PhysicsActorRagdoll`, `RTHuman`, `RtVFX`, `RtLightAnimation`, `RtColorAnimation`, `RtScaleAnimation`, `RtFlowControl`, `RtLivingWorld`, `RuntimeTerrainBound`, `ControlBinding`, `RtCoverHint`.
  - Besides each table's `Remove` method, object destruction calls some
    of them directly (`Object_Destroy` 0x82409F98 for `RtCoverHint`,
    `TerrainObject_Destroy` 0x82402840 for `TerrainObject`).
  - Inferred: these are the components an object gains and loses while
    it lives; the others stay for the object's whole life.
- Traced: **keyed table destructors** (40 functions,
  `CompTableKeyed_<Name>_Destroy`, 120 bytes each). A keyed table's
  destructor empties the store (0x823DA838), destroys its two hash maps
  (+0x34 and +0x50), puts the base virtual table back and frees the table
  when the flag's bit 0 is set. The table each belongs to was found from
  the keyed builder (`CompTable_InitKeyed_<Name>`) that installs its
  virtual table: `RedEffectTweak`, `EffectModel`, `OSMParameter`, `OSMStateParameter`, `ConstraintLink`, `DamageChunks`, `BuildingCollapseAnim`, `MaterialEmitter`, `AtmosphereBase`, `DisableMaterialEffect`, `DisableDamageEffect`, `EffectVelocityControl`, `VehiclePart`, `GenericLOD`, and 26 keyed tables known only by their global
  (0x83656008 to 0x83658698).
- Traced: `CompTable_Init_SceneObject` 0x823D3868 builds the
  `SceneObject` table: record size 8, 256 slots, hash constant
  0x9E3779B9, registered with `CompStore_Register`.
- Fix: the table with virtual table 0x820DC520, listed as `?` in
  [components.md](components.md), is `Rope` (its `Set` jumps to
  `CompTable_Rope_Insert` 0x823D4098, which `Comp_Load_Rope` also
  calls).
- The port: `m2-assets` reads component records straight from the layers
  and does not count changes per table. Nothing in the port depends on the
  change count yet.

## The port today

| What | 360 | Rust |
|---|---|---|
| Setting a record twice | counted once (the count changes only when the store grows) | no count |
| Run-time components | 25 tables can lose a record while the object lives | not modelled per table |

## Port checklist

1. If the port keeps per-table change counts (for example to rebuild
   caches), bump them only when a record is really added or removed.
2. Treat the 25 tables with typed erases as the components objects gain
   and lose at run time; the others last for the object's life.

## Measurement

Coverage: 215 functions newly cited (214 named, tag
`compins-2026-12-02`; `CompTable_Init_SceneObject` was already named):
8,012 to 8,227 of 38,832 functions (20.63% to 21.19%). Every function of
0x823D0000-0x823D7FFF is now cited.

## Still open

- Which components the 26 keyed tables known only by their global hold.
- What reads the change count (+0x48).
