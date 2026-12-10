# Component schemas, string pools and manager destructors

This page covers the uncited functions of 0x823E0000-0x8240FFFF of the
Xbox 360 program:

- how the slow reader of [components.md](components.md) reads one named
  field;
- enumerations and string pools;
- the start-up and shutdown of the component system;
- the destructors of the runtime managers of
  [runtime-managers.md](runtime-managers.md);
- two bone-controller runtimes and a few object helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `rtmgr2-2026-12-02`).

## Summary

- Traced: **reading a field by name** (the slow path).
  - `Schema_ReadFieldTable` 0x823E7CA0 reads a table's field list from the
    layer. Each field is 16 bytes: type, name hash, byte offset (+0xC),
    and for bit fields a shift (+0xE) and a width (+0xF).
  - Getters take a field name and a default value: `Schema_GetInt`
    0x823E7F50, `Schema_GetFloat` 0x823E8048, `Schema_GetBits`
    0x823E8610, `Schema_GetEnum` 0x823E8490, `Schema_GetVec3` 0x823E8328
    and `Schema_GetTransform` 0x823E8158. Each looks the name up, seeks to
    the field and reads it. A missing field gives the default.
  - Types (`Schema_ReadIntOfType` 0x823E7E40): 1 and 2 are 8-bit, 3 and 4
    16-bit, 5, 6 and 9 32-bit, 7 float, 9 enum, 10 three floats, 11 a
    transform. An int asked for as a float is converted, and a float
    asked for as an int is truncated.
  - A bit field is `(value >> (bits − shift − width)) & (2^width − 1)`,
    where bits is the size of the stored type.
- Traced: **enumerations.** At start-up each named enum is built
  (`EnumBuilder_Begin` 0x823E7AC8, `EnumBuilder_AddValue` 0x823E7B48,
  `EnumBuilder_End` 0x823E7BA0) as pairs of (value-name hash, value) and
  kept in a map by the enum's name hash (0x83658B6C).
  `Enum_LookupValue` 0x823E7C18 finds a value. `Schema_ReadEnumTables`
  0x823E7880 reads a layer's enum list into the map 0x83134490.
- Traced: **string pools.** `StringPool_Intern` 0x823E8700 stores a
  string once under its name hash and returns the stored copy. A big
  pool (0x83134494: up to 131,072 strings in about 2 MB) is used unless a
  small one (0x83134498: 128 strings in 8 KB) is set. When the pool is
  full, the string is not stored and the caller gets the text
  `**NO MORE STRING POOL STORAGE**`.
- Traced: two loaders that go through the pool.
  - `Comp_Load_ObjectName` 0x823E8798 reads an object's name (or only
    its hash when the byte 0x8313447E is set) and adds a record to table
    0x83651124, with the name hash as second key when that table's flag
    bit 1 is set. An empty name is skipped unless the byte 0x82B7524A is
    set. An unnamed record reads `NO NAME`.
  - `Comp_Load_PointLocation` 0x823E88E0 reads a transform and a name.
  - Inferred: 0x83651124 is the object-name table. The player's side is
    found in it by the hash 0x30E4A26F ([reporters.md](reporters.md)).
    [runtime-managers.md](runtime-managers.md) calls the same address the
    waiting-for-resources set. Open: which is right.
- Traced: **component system start and stop.** `Components_Init`
  0x824088A0 sets up the iterator pool and the registry.
  `CompTables_ReserveAll` 0x82408970 asks each table for its wanted size
  (+0x3C) and reserves that much (+0x20), then sets the byte 0x83134482.
  `CompTables_ClearAll` 0x82408AC0 empties every table and clears the
  byte. `Components_Shutdown` 0x824088C8 frees the enum maps.
- Traced: **manager destructors.** The deleting destructor (slot +0x00)
  of 70 runtime managers, named by the component in their type-info slot
  or their activate method (`RtMgr_<Component>_Destroy`). For 15 of them
  the component is not yet known and the name gives the method table's
  address instead. Most of those are the bone-controller managers whose
  methods sit outside defined functions.
- Traced: **bone-controller runtimes.**
  - `BoneCtrlStrapOn` (record 0x8C): `BoneCtrlStrapOn_Ctor` 0x8240C288
    copies the record and zeroes its state. `BoneCtrlStrapOn_Step`
    0x8240C500 adds the step to a timer (+0xA8) and reads the owner's
    world transform. `BoneCtrlStrapOn_Apply` 0x8240C590 and
    `BoneCtrlStrapOn_Solve` 0x8240C928 (3,212 bytes) move the bones.
    Open: the solve in detail.
  - `BoneCtrlTentacle` (record 0x38): `BoneCtrlTentacle_Ctor` 0x8240D5C8
    builds its chain from the object's model (`BoneCtrlTentacle_Build`
    0x8240D798). `BoneCtrlTentacle_Step` 0x8240DAF8 adds the step to a
    timer (+0x7C) and follows the model's bone.
- Traced: **object helpers.**
  - `Weapon_RestoreHolderFromOwnerGuid` 0x823F8B48: when a projectile,
    trigger or thrown weapon becomes active and has a `RuntimeOwnerGuid`
    record, it is coupled back to that holder and the record is dropped.
  - `ObjModel_SetTransformMarkMoved` 0x824084E0 writes a packed
    transform into the object model record. When the record has flag
    0x2000 but not 0x4000, it sets 0x4000 and calls 0x823F8670 once.
  - `SceneObject_ApplyTemplateFlags` 0x824099A8 (from `Template_Spawn`)
    copies bits of a record in table 0x83655FD4 into the new object's
    scene flags.
- The port: `m2-assets` reads every shipped table on the fixed layout
  ([components.md](components.md) measured that all shipped tables match
  their versions), so it needs no schema getters. The string pool's limits
  and the strap-on and tentacle controllers are not in the port.

## The port today

| What | 360 | Rust |
|---|---|---|
| Field read by name | getters with defaults, bit fields by shift and width | fixed layouts only (enough for shipped data) |
| Strap-on and tentacle bone controllers | own runtimes with timers | not checked |
| Weapon re-coupled to its owner on activate | `RuntimeOwnerGuid` | not checked |

## Port checklist

1. When a weapon with a recorded owner (`RuntimeOwnerGuid`) becomes
   active, attach it back to that owner and drop the record.
2. Add strap-on and tentacle bone controllers (records 0x8C and 0x38)
   when their bones are needed.

## Measurement

Coverage: 145 functions newly cited (all named, tag `rtmgr2-2026-12-02`):
8,913 to 9,058 of 38,832 functions (22.95% to 23.33%). Every function of
0x823A0000-0x8240FFFF is now cited.

## Still open

- Whether 0x83651124 is the object-name table or the
  waiting-for-resources set.
- The 15 manager tables known only by address.
- `BoneCtrlStrapOn_Solve` in detail.
- 0x8240E630-0x8240F748: an animation resource's methods, named by
  inference from their method tables (`ResRegAnimation_*`,
  `AnimPlayerRes_*`, `ObjV820EB75C_Method`).

## Every function (address and name)

0x823F9E58 `RtMgr_WeaponThrown_Destroy`, 0x823F9FA0 `RtMgr_WeaponTrigger_Destroy`, 0x823FA238 `RtMgr_Equipment_Destroy`, 0x823FA528 `RtMgr_Vehicle_Destroy`, 0x823FAB10 `RtMgr_CameraShake_Destroy`, 0x823FB968 `RtMgr_HumanAnimationSystem_Destroy`, 0x823FBC00 `RtMgr_VehicleAnimationSet_Destroy`, 0x823FBC58 `RtMgr_V820EA9D0_Destroy`, 0x823FBCB0 `RtMgr_V820EA9F4_Destroy`, 0x823FBD10 `RtMgr_V820EAA18_Destroy`, 0x823FBD68 `RtMgr_V820EAA3C_Destroy`, 0x823FBDC0 `RtMgr_V820EAA60_Destroy`, 0x823FBE18 `RtMgr_V820EAA84_Destroy`, 0x823FBE70 `RtMgr_V820EAAA8_Destroy`, 0x823FBEC8 `RtMgr_V820EAACC_Destroy`, 0x823FBF28 `RtMgr_V820EAAF0_Destroy`, 0x823FC6B8 `RtMgr_HomingTarget_Destroy`, 0x823FC7C0 `RtMgr_HomingProjectile_Destroy`, 0x823FD4E8 `RtMgr_PropPhysics_Destroy`, 0x823FD920 `RtMgr_DebrisPhysics_Destroy`, 0x823FDB08 `RtMgr_BoatPhysics_Destroy`, 0x823FDCF0 `RtMgr_CarPhysicsV2_Destroy`, 0x823FDE98 `RtMgr_TankPhysics_Destroy`, 0x823FE070 `RtMgr_HelicopterPhysics_Destroy`, 0x823FE248 `RtMgr_JetPhysics_Destroy`, 0x823FE448 `RtMgr_HumanPhysics_Destroy`, 0x823FE868 `RtMgr_ControllerLW_Destroy`, 0x823FEA48 `RtMgr_Winch_Destroy`, 0x823FEE28 `RtMgr_EntranceParameters_Destroy`, 0x823FF058 `RtMgr_SceneObject_Destroy`, 0x823FF228 `RtMgr_ProjectilePhysics_Destroy`, 0x823FF3B8 `RtMgr_Pickup_Destroy`, 0x823FF568 `RtMgr_Explosive_Destroy`, 0x823FF700 `RtMgr_HibernationControl2_Destroy`, 0x823FFD00 `RtMgr_Squad_Destroy`, 0x823FFDA8 `RtMgr_RoadIntersection_Destroy`, 0x823FFE10 `RtMgr_V820EAF28_Destroy`, 0x823FFE78 `RtMgr_PopulationDynamicRoad_Destroy`, 0x824003F8 `RtMgr_Ai_Destroy`, 0x82400718 `RtMgr_Stimulus_Destroy`, 0x824007A8 `RtMgr_Alarm_Destroy`, 0x824008F8 `RtMgr_CoverHintOffset_Destroy`, 0x82400AA8 `RtMgr_FactionZone_Destroy`, 0x82400AF0 `RtMgr_AiWaterZone_Destroy`, 0x82400B48 `RtMgr_V820EB0B4_Destroy`, 0x82400B90 `RtMgr_V820EB0D8_Destroy`, 0x82400BD8 `RtMgr_V820EB0FC_Destroy`, 0x82400E38 `RtMgr_BoneCtrlFakeWheel_Destroy`, 0x82400F50 `RtMgr_SphereRegion_Destroy`, 0x82401068 `RtMgr_CircleRegion_Destroy`, 0x82401110 `RtMgr_Seat_Destroy`, 0x82401380 `RtMgr_Turret_Destroy`, 0x82402020 `RtMgr_RuntimeScrub_Destroy`, 0x824029D8 `RtMgr_TerrainObject_Destroy`, 0x82403560 `RtMgr_FlareObject_Destroy`, 0x82403710 `RtMgr_SoundRuinKey_Destroy`, 0x82403A20 `RtMgr_SoundEffect_Destroy`, 0x82403B80 `RtMgr_SoundAmbience_Destroy`, 0x82403E00 `RtMgr_MusicSource_Destroy`, 0x82403F60 `RtMgr_MusicRegion_Destroy`, 0x824041B8 `RtMgr_DebrisEffect_Destroy`, 0x824043A0 `RtMgr_RedEffectComponent_Destroy`, 0x82404940 `RtMgr_Ignitor_Destroy`, 0x82404BB0 `RtMgr_Ribbon_Destroy`, 0x82404D28 `RtMgr_SpeedLimit_Destroy`, 0x82404EB8 `RtMgr_EffectVelocityControl_Destroy`, 0x824051A0 `RtMgr_VehiclePart_Destroy`, 0x824051E8 `RtMgr_V820EB558_Destroy`, 0x824057F8 `RtMgr_RtDebris_Destroy`, 0x824058D8 `RtMgr_V820EB5E8_Destroy`, 0x824083E0 `ObjV820EB60C_Destroy`, 0x82408428 `ObjV820EB62C_Destroy`, 0x82408780 `ObjV820EA978_Destroy`, 0x824087C8 `ObjV820EB61C_Destroy`, 0x82408810 `ObjV820EB63C_Destroy`, 0x82408858 `ObjV820EB64C_Destroy`, 0x823E7880 `Schema_ReadEnumTables`, 0x823E7AC8 `EnumBuilder_Begin`, 0x823E7B48 `EnumBuilder_AddValue`, 0x823E7BA0 `EnumBuilder_End`, 0x823E7C18 `Enum_LookupValue`, 0x823E7CA0 `Schema_ReadFieldTable`, 0x823E7E40 `Schema_ReadIntOfType`, 0x823E7F50 `Schema_GetInt`, 0x823E8048 `Schema_GetFloat`, 0x823E8158 `Schema_GetTransform`, 0x823E8328 `Schema_GetVec3`, 0x823E8490 `Schema_GetEnum`, 0x823E8610 `Schema_GetBits`, 0x823E8700 `StringPool_Intern`, 0x823E8798 `Comp_Load_ObjectName`, 0x823E88E0 `Comp_Load_PointLocation`, 0x823E8998 `HashMap_FindA`, 0x823E8A00 `HashMap_SetA`, 0x823E8A60 `HashMap512_Init`, 0x823E8AC8 `HashMap_FindB`, 0x823E8B30 `HashMap_SetB`, 0x823E8B90 `HashMap_FindC`, 0x823E8BF8 `HashMap_Init`, 0x823E8C70 `StringPoolBig_Add`, 0x823E8D60 `StringPoolBig_Find`, 0x823E8DD0 `StringPoolSmall_Add`, 0x823E8EB0 `StringPoolSmall_Find`, 0x823F81F8 `SceneObjRec_Copy`, 0x823F8408 `Object_WorldTransformInto`, 0x823F8440 `SceneObject_GetTransform`, 0x823F8708 `Res_FindAnimSet`, 0x823F8748 `ScrubObject_MaxPartValue`, 0x823F8858 `LightObject_FitToModel`, 0x823F8B48 `Weapon_RestoreHolderFromOwnerGuid`, 0x823FB180 `HumanAnimSys_Teardown`, 0x823FB2F8 `AnimSys_EnsureRuntime`, 0x823FB3E8 `AnimSys_ReleaseRuntime`, 0x82408470 `ObjModel_SetTransformFromPacked`, 0x824084E0 `ObjModel_SetTransformMarkMoved`, 0x82408580 `SceneObject_WriteTransformAndRadius`, 0x82408650 `SceneObject_CheckFlags`, 0x824086D0 `ObjList_DeleteAll`, 0x824088A0 `Components_Init`, 0x824088C8 `Components_Shutdown`, 0x82408970 `CompTables_ReserveAll`, 0x82408AC0 `CompTables_ClearAll`, 0x824099A8 `SceneObject_ApplyTemplateFlags`, 0x8240C120 `CompTableListened_Erase`, 0x8240C288 `BoneCtrlStrapOn_Ctor`, 0x8240C3B8 `BoneCtrlStrapOn_DeletingDtor`, 0x8240C418 `BoneCtrlStrapOn_Reset`, 0x8240C500 `BoneCtrlStrapOn_Step`, 0x8240C590 `BoneCtrlStrapOn_Apply`, 0x8240C928 `BoneCtrlStrapOn_Solve`, 0x8240D5C8 `BoneCtrlTentacle_Ctor`, 0x8240D6A0 `BoneCtrlTentacle_DeletingDtor`, 0x8240D708 `BoneCtrlTentacle_FreeBuffers`, 0x8240D798 `BoneCtrlTentacle_Build`, 0x8240DAF8 `BoneCtrlTentacle_Step`, 0x8240E630 `Obj_GetField44`, 0x8240E638 `ResRegAnimation_DeletingDtor`, 0x8240E688 `ResRegAnimation_Dtor`, 0x8240E6E8 `IdList_IndexOf`, 0x8240E730 `ResRegAnimation_Load`, 0x8240EDE0 `ResRegAnimation_Unload`, 0x8240EFD0 `ResRegAnimation_ReleaseStreams`, 0x8240F1C8 `AnimPlayerRes_DeletingDtor`, 0x8240F2B0 `AnimPlayerRes_FreeBase`, 0x8240F748 `ObjV820EB75C_Method`.
