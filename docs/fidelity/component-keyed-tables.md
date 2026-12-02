# Keyed component tables: listeners, link removal and builders

This page covers the uncited functions of 0x823B0000-0x823CFFFF of the
Xbox 360 program. They are the per-table methods of the **keyed**
component tables of [components.md](components.md) (the tables that can
hold more than one record per object, such as links and seats), and the
builders of the named tables.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `compkeyed-2026-12-02`). The typed inserts and erases
are in [component-table-inserts.md](component-table-inserts.md).

## Summary

- Traced: **a keyed table tells its listeners about each change.** The
  store calls three of the table's virtual methods:
  - +0x58 (`_OnAdded`) after a new record goes in (`CompStore_Insert`
    0x823D9E10);
  - +0x5C (`_OnReplaced`) when an insert overwrites the record already held
    under that key;
  - +0x60 (`_OnRemoved`) from `CompStore_Remove` 0x823DA4F8.

  Each table's version walks a list of listeners at +0x74 (linked through
  each listener's +4) and calls the listener's matching method (+0x4, +0x8
  or +0xC) with the table, the object, the second key, the id and the
  record. 66 to 68 tables have their own copy of each.
- Traced: **removing all of an object's records** (`_RemoveAllOf`, slot
  +0x64, 56 tables). It looks up the first record for the object, removes
  it, and starts over until none is left.
- Traced: **removing one link** (`_RemoveLink`, slot +0x70, 56 tables).
  Over the object's records it finds the first whose second key (the
  array at +0x6C) equals the object given, removes that one record and
  stops. Eight of them (`Relationship`, `SeatLink`, `EntranceLink`,
  `ConstraintLink` and four known only by their global) start the walk
  with an option word of 0; the other 48 pass the inverse of bit 3 of the
  table's flags (+0x8). Open: what that option changes in the walk.
- Traced: **keyed table destructors** for the other 62 keyed tables, the
  same shape as on [component-table-inserts.md](component-table-inserts.md).
  With those 40, all 102 keyed tables now have a named destructor.
- Traced: the `SceneObject` table's destructor (`CompTable_SceneObject_Destroy`
  0x823CB9A8): its virtual table 0x820E2450 is installed by the start-up
  function that calls `CompTable_Init_SceneObject`.
- Traced: 66 named-table builders (`CompTable_Init_<Name>`, named in an
  earlier round but not cited) fill the table's header (record size,
  capacity 256, the hash constant 0x9E3779B9) and register it.
- The port: `m2-assets` loads links and seats as plain lists. Nothing is
  told when a link is added, replaced or removed at run time.

## The port today

| What | 360 | Rust |
|---|---|---|
| A record added, replaced or removed in a keyed table | listeners on the table are called | no listeners |
| Removing one link between two objects | first record with that second key only | not modelled |

## Port checklist

1. Give the port's run-time link tables (seats, riders, entrances,
   constraints) add, replace and remove notifications, so that systems
   holding a link hear when it goes.
2. Removing a link removes only the first record that names the other
   object.

## Measurement

Coverage: 442 functions newly cited (376 named, tag
`compkeyed-2026-12-02`; 66 builders were already named): 8,227 to 8,669
of 38,832 functions (21.19% to 22.32%). Every function of
0x823B0000-0x823CFFFF is now cited.

## Still open

- Who adds listeners to a keyed table's list (+0x74), and for which
  tables.
- Which components the 29 keyed tables known only by their global hold.

## Every function (address and table)

Keyed tables are named `CompTableKeyed_<Name>_<Method>`; tables known only by their global use that address as the name.

**`_OnAdded` (vtable +0x58)**: 0x823B01F0 CameraTurret, 0x823B0490 CameraTank, 0x823B14E0 ControllerTurret, 0x823B1780 ControllerWeapon, 0x823B1A20 WeaponCoupling, 0x823B1CC0 TurretCoupling, 0x823B38A8 Relationship, 0x823B39D8 Association, 0x823B3E30 CoverHintOffset, 0x823B4288 AiHintNode, 0x823B4898 Label, 0x823B5218 SeatLink, 0x823B5668 EntranceLink, 0x823B5A60 EntranceToSeat, 0x823B5D00 SeatToSeat, 0x823B5FA0 Rider, 0x823B60C0 RiderLink, 0x823B66C8 RoadIntersectionHint, 0x823B7558 PopulationSimpleSpawner, 0x823B79B0 PopulationList, 0x823B8D70 MaterialMapping, 0x823B9010 ModifierKey, 0x823B92B0 ParticleKey, 0x823B9550 SoundKey, 0x823B99A8 DrivingKey, 0x823BABF8 NodeHealth, 0x823BB050 DebrisEffect, 0x823BB2F0 TreeFoliage, 0x823BBFC0 RedEffectTweak, 0x823BC418 EffectModel, 0x823BCF18 OSMParameter, 0x823BD1B8 OSMStateParameter, 0x823BD450 ConstraintLink, 0x823BD6F0 DamageChunks, 0x823BDCF0 BuildingCollapseAnim, 0x823BE2A0 MaterialEmitter, 0x823BE540 AtmosphereBase, 0x823BEB50 DisableMaterialEffect, 0x823BEDF0 DisableDamageEffect, 0x823BF5A8 EffectVelocityControl, 0x823BFBA8 VehiclePart, 0x823BFE48 GenericLOD, 0x823C0EF8 83656084, 0x823C1190 83656100, 0x823C1570 83656260, 0x823C2E98 836568D0, 0x823C3138 8365694C, 0x823C3590 83656A14, 0x823C3830 83656A90, 0x823C3C20 83656B58, 0x823C4958 83656DE8, 0x823C5690 83657078, 0x823C5930 836570F4, 0x823C6448 836573D0, 0x823C74F0 836576F8, 0x823C7C10 83657858, 0x823C8008 83657920, 0x823C8BA0 83657B18, 0x823C8CD0 83657B94, 0x823C8E00 83657C14, 0x823C93F8 83657D78, 0x823C9A88 83657F28, 0x823C9BB8 83657FA8, 0x823C9E40 836580C4, 0x823CA498 836582A0, 0x823CB518 83658698.

**`_OnReplaced` (+0x5C)**: 0x823B0250 CameraTurret, 0x823B04F0 CameraTank, 0x823B1540 ControllerTurret, 0x823B17E0 ControllerWeapon, 0x823B1A80 WeaponCoupling, 0x823B1D20 TurretCoupling, 0x823B3908 Relationship, 0x823B3A38 Association, 0x823B3E90 CoverHintOffset, 0x823B42E8 AiHintNode, 0x823B48F8 Label, 0x823B5278 SeatLink, 0x823B56C8 EntranceLink, 0x823B5AC0 EntranceToSeat, 0x823B5D60 SeatToSeat, 0x823B6000 Rider, 0x823B6120 RiderLink, 0x823B6728 RoadIntersectionHint, 0x823B75B8 PopulationSimpleSpawner, 0x823B7A10 PopulationList, 0x823B8DD0 MaterialMapping, 0x823B9070 ModifierKey, 0x823B9310 ParticleKey, 0x823B95B0 SoundKey, 0x823B9A08 DrivingKey, 0x823BAC58 NodeHealth, 0x823BB0B0 DebrisEffect, 0x823BB350 TreeFoliage, 0x823BC020 RedEffectTweak, 0x823BC478 EffectModel, 0x823BCF78 OSMParameter, 0x823BD218 OSMStateParameter, 0x823BD4B0 ConstraintLink, 0x823BD750 DamageChunks, 0x823BDD50 BuildingCollapseAnim, 0x823BE300 MaterialEmitter, 0x823BE5A0 AtmosphereBase, 0x823BEBB0 DisableMaterialEffect, 0x823BEE50 DisableDamageEffect, 0x823BF608 EffectVelocityControl, 0x823BFC08 VehiclePart, 0x823BFEA8 GenericLOD, 0x823C0CC0 83656008, 0x823C0F58 83656084, 0x823C11F0 83656100, 0x823C15D0 83656260, 0x823C2EF8 836568D0, 0x823C3198 8365694C, 0x823C35F0 83656A14, 0x823C3890 83656A90, 0x823C3C80 83656B58, 0x823C49B8 83656DE8, 0x823C56F0 83657078, 0x823C5990 836570F4, 0x823C64A8 836573D0, 0x823C7550 836576F8, 0x823C7C70 83657858, 0x823C8068 83657920, 0x823C8C00 83657B18, 0x823C8D30 83657B94, 0x823C8E60 83657C14, 0x823C9458 83657D78, 0x823C9AE8 83657F28, 0x823C9C18 83657FA8, 0x823C9EA0 836580C4, 0x823CA4F8 836582A0, 0x823CB578 83658698.

**`_OnRemoved` (+0x60)**: 0x823B0010 CameraHelicopter, 0x823B02B0 CameraTurret, 0x823B0550 CameraTank, 0x823B15A0 ControllerTurret, 0x823B1840 ControllerWeapon, 0x823B1AE0 WeaponCoupling, 0x823B1D80 TurretCoupling, 0x823B3968 Relationship, 0x823B3A98 Association, 0x823B3EF0 CoverHintOffset, 0x823B4348 AiHintNode, 0x823B4958 Label, 0x823B52D8 SeatLink, 0x823B5728 EntranceLink, 0x823B5B20 EntranceToSeat, 0x823B5DC0 SeatToSeat, 0x823B6060 Rider, 0x823B6180 RiderLink, 0x823B6788 RoadIntersectionHint, 0x823B7618 PopulationSimpleSpawner, 0x823B7A70 PopulationList, 0x823B8E30 MaterialMapping, 0x823B90D0 ModifierKey, 0x823B9370 ParticleKey, 0x823B9610 SoundKey, 0x823B9A68 DrivingKey, 0x823BACB8 NodeHealth, 0x823BB110 DebrisEffect, 0x823BB3B0 TreeFoliage, 0x823BC080 RedEffectTweak, 0x823BC4D8 EffectModel, 0x823BCFD8 OSMParameter, 0x823BD278 OSMStateParameter, 0x823BD510 ConstraintLink, 0x823BD7B0 DamageChunks, 0x823BDDB0 BuildingCollapseAnim, 0x823BE360 MaterialEmitter, 0x823BE600 AtmosphereBase, 0x823BEC10 DisableMaterialEffect, 0x823BEEB0 DisableDamageEffect, 0x823BF668 EffectVelocityControl, 0x823BFC68 VehiclePart, 0x823BFF08 GenericLOD, 0x823C0D20 83656008, 0x823C0FB8 83656084, 0x823C1250 83656100, 0x823C1630 83656260, 0x823C2F58 836568D0, 0x823C31F8 8365694C, 0x823C3650 83656A14, 0x823C38F0 83656A90, 0x823C3CE0 83656B58, 0x823C4A18 83656DE8, 0x823C5750 83657078, 0x823C59F0 836570F4, 0x823C6508 836573D0, 0x823C75B0 836576F8, 0x823C7CD0 83657858, 0x823C80C8 83657920, 0x823C8C60 83657B18, 0x823C8D90 83657B94, 0x823C8EC0 83657C14, 0x823C94B8 83657D78, 0x823C9B48 83657F28, 0x823C9C78 83657FA8, 0x823C9F00 836580C4, 0x823CA558 836582A0, 0x823CB5D8 83658698.

**`_RemoveAllOf` (+0x64)**: 0x823B0138 CameraTurret, 0x823B03D8 CameraTank, 0x823B1428 ControllerTurret, 0x823B16C8 ControllerWeapon, 0x823B1968 WeaponCoupling, 0x823B1C08 TurretCoupling, 0x823B37F0 Relationship, 0x823B3D78 CoverHintOffset, 0x823B41D0 AiHintNode, 0x823B47E0 Label, 0x823B5160 SeatLink, 0x823B55B0 EntranceLink, 0x823B59A8 EntranceToSeat, 0x823B5C48 SeatToSeat, 0x823B5EE8 Rider, 0x823B6610 RoadIntersectionHint, 0x823B74B0 PopulationSimpleSpawner, 0x823B78F8 PopulationList, 0x823B8CB8 MaterialMapping, 0x823B8F58 ModifierKey, 0x823B91F8 ParticleKey, 0x823B9498 SoundKey, 0x823B98F0 DrivingKey, 0x823BAB40 NodeHealth, 0x823BAF98 DebrisEffect, 0x823BB238 TreeFoliage, 0x823BBF08 RedEffectTweak, 0x823BC360 EffectModel, 0x823BCE60 OSMParameter, 0x823BD100 OSMStateParameter, 0x823BD398 ConstraintLink, 0x823BD638 DamageChunks, 0x823BDC38 BuildingCollapseAnim, 0x823BE1E8 MaterialEmitter, 0x823BE488 AtmosphereBase, 0x823BEA98 DisableMaterialEffect, 0x823BED38 DisableDamageEffect, 0x823BF500 EffectVelocityControl, 0x823BFB00 VehiclePart, 0x823BFD90 GenericLOD, 0x823C0BA8 83656008, 0x823C0E40 83656084, 0x823C10D8 83656100, 0x823C3080 8365694C, 0x823C34D8 83656A14, 0x823C3778 83656A90, 0x823C3B68 83656B58, 0x823C48A0 83656DE8, 0x823C55D8 83657078, 0x823C5878 836570F4, 0x823C6390 836573D0, 0x823C7438 836576F8, 0x823C7B58 83657858, 0x823C7F50 83657920, 0x823C8AE8 83657B18, 0x823CB460 83658698.

**`_RemoveLink` (+0x70)**: 0x823B0070 CameraTurret, 0x823B0310 CameraTank, 0x823B1360 ControllerTurret, 0x823B1600 ControllerWeapon, 0x823B18A0 WeaponCoupling, 0x823B1B40 TurretCoupling, 0x823B3730 Relationship, 0x823B3CB0 CoverHintOffset, 0x823B4108 AiHintNode, 0x823B4718 Label, 0x823B50A0 SeatLink, 0x823B54F0 EntranceLink, 0x823B58E0 EntranceToSeat, 0x823B5B80 SeatToSeat, 0x823B5E20 Rider, 0x823B6548 RoadIntersectionHint, 0x823B73E8 PopulationSimpleSpawner, 0x823B7830 PopulationList, 0x823B8BF0 MaterialMapping, 0x823B8E90 ModifierKey, 0x823B9130 ParticleKey, 0x823B93D0 SoundKey, 0x823B9828 DrivingKey, 0x823BAA78 NodeHealth, 0x823BAED0 DebrisEffect, 0x823BB170 TreeFoliage, 0x823BBE40 RedEffectTweak, 0x823BC298 EffectModel, 0x823BCD98 OSMParameter, 0x823BD038 OSMStateParameter, 0x823BD2D8 ConstraintLink, 0x823BD570 DamageChunks, 0x823BDB70 BuildingCollapseAnim, 0x823BE120 MaterialEmitter, 0x823BE3C0 AtmosphereBase, 0x823BE9D0 DisableMaterialEffect, 0x823BEC70 DisableDamageEffect, 0x823BF438 EffectVelocityControl, 0x823BFA38 VehiclePart, 0x823BFCC8 GenericLOD, 0x823C0AE8 83656008, 0x823C0D80 83656084, 0x823C1018 83656100, 0x823C2FB8 8365694C, 0x823C3410 83656A14, 0x823C36B0 83656A90, 0x823C3AA8 83656B58, 0x823C47D8 83656DE8, 0x823C5510 83657078, 0x823C57B0 836570F4, 0x823C62C8 836573D0, 0x823C7370 836576F8, 0x823C7A90 83657858, 0x823C7E88 83657920, 0x823C8A20 83657B18, 0x823CB398 83658698.

**`_Destroy` (+0x8)**: 0x823CB930 83658140, 0x823CB9A8 SceneObject, 0x823CBD18 83651124, 0x823CBD90 ModelName, 0x823CBE08 Path, 0x823CBE80 836512A4, 0x823CBF50 PhysicalLink, 0x823CBFC8 DestructionLink, 0x823CC040 Rotor, 0x823CC0B8 BoneCtrlLookAt, 0x823CC130 BoneCtrlRotationCopy, 0x823CC1A8 BoneCtrlFakeWheel, 0x823CC220 MaterialCtrlTankTread, 0x823CC298 BoneCtrlLocalRotation, 0x823CC310 BoneCtrlLocalTranslation, 0x823CC388 BoneCtrlTentacle, 0x823CC400 BoneCtrlStrapOn, 0x823CC478 BoneCtrlJostle, 0x823CC4F0 BoneCtrlWind, 0x823CC618 PhysicsPropertyCrashable, 0x823CC950 _CarWheel, 0x823CCCE0 Turret, 0x823CCD58 Door, 0x823CCDD0 DoorCoupling, 0x823CCE48 PoweredGate, 0x823CCEC0 ConnectPoint, 0x823CD300 SquadUnitLink, 0x823CD378 SquadSource, 0x823CD6B0 SpawnOnDeath, 0x823CD780 Pickup, 0x823CD958 EquipmentDock, 0x823CD9D0 EquipmentLink, 0x823CDA48 AnimationResponse, 0x823CDB18 CameraCarPresetLink, 0x823CDB90 CameraHelicopter, 0x823CDC08 CameraTurret, 0x823CDC80 CameraTank, 0x823CDFB8 ControllerTurret, 0x823CE030 ControllerWeapon, 0x823CE0A8 WeaponCoupling, 0x823CE120 TurretCoupling, 0x823CE6C0 Relationship, 0x823CE738 Association, 0x823CE808 CoverHintOffset, 0x823CE8D8 AiHintNode, 0x823CEA00 Label, 0x823CEBD8 SeatLink, 0x823CECA8 EntranceLink, 0x823CED78 EntranceToSeat, 0x823CEDF0 SeatToSeat, 0x823CEE68 Rider, 0x823CEEE0 RiderLink, 0x823CF008 RoadIntersectionHint, 0x823CF2E8 PopulationSimpleSpawner, 0x823CF3B8 PopulationList, 0x823CF7A0 MaterialMapping, 0x823CF818 ModifierKey, 0x823CF890 ParticleKey, 0x823CF908 SoundKey, 0x823CF9D8 DrivingKey, 0x823CFD68 NodeHealth, 0x823CFE38 DebrisEffect, 0x823CFEB0 TreeFoliage.

**Named table builders** (`CompTable_Init_<Name>`, already named): 0x823B6EC8 PointLocation, 0x823B81A0 PathData, 0x823C1408 RuntimeAlternatingFire, 0x823C1690 RuntimeVelocity, 0x823C19A0 RuntimeTimer, 0x823C1AF8 RuntimeAssetRef, 0x823C2058 RuntimeSoundRuinKey, 0x823C21B0 RuntimeSoundEffect, 0x823C2308 RuntimeSoundAmbience, 0x823C2460 RuntimeMusicRegion, 0x823C2A28 RuntimeObjectiveMarker, 0x823C2B88 RuntimeScriptCallback, 0x823C2CE0 RuntimeScrub, 0x823C3258 RuntimeHeadLookAt, 0x823C3EF8 RuntimeAnimationParams, 0x823C40B0 RuntimeLayerId, 0x823C4208 RuntimeRiderDiveEnter, 0x823C4360 RuntimeRiderCrawlExit, 0x823C44C0 RuntimeVehicleCrawlExits, 0x823C4680 RuntimeClaim, 0x823C4A78 RuntimeLastDamageApplied, 0x823C4C30 RuntimeTravelGroup, 0x823C4E48 RuntimeHomingWeapon, 0x823C4FA8 RuntimeHomingProjectile, 0x823C5108 RuntimeHomingTarget, 0x823C5260 RuntimeLaserDesignator, 0x823C5A50 RuntimeMassiveSubscriber, 0x823C5D00 PhysicsActorRagdoll, 0x823C5E58 RTHuman, 0x823C5FB8 RtPopHint, 0x823C6170 RtPopMembership, 0x823C6568 RtDriverData, 0x823C6720 RtJunction, 0x823C6938 RtRedEffect, 0x823C6B50 RtVFX, 0x823C6E00 RtLightAnimation, 0x823C6F60 RtColorAnimation, 0x823C70C0 RtScaleAnimation, 0x823C7218 RtAlphaAnimation, 0x823C7770 RtFlowCycleTimer, 0x823C78D0 RtRoadIntersection, 0x823C7D30 RtLivingWorld, 0x823C8128 RuntimeTerrainBound, 0x823C8280 ContextAction, 0x823C83D8 Model, 0x823C85F0 CenterOfMassInWorld, 0x823C8808 RuntimeRope, 0x823C8F20 AnimationController, 0x823C9138 ControlBinding, 0x823C9290 BoneControllerRuntime, 0x823C9518 RtCoverHint, 0x823C9670 RtAlarm, 0x823C9CD8 SpawnerAdjust, 0x823C9F60 TerrainGuidMappingHighResToLowRes, 0x823CA118 SysPathRoadIndex, 0x823CA2D0 SysPathIntersectionIndex, 0x823CA5C8 RuntimeEntrance, 0x823CA720 RuntimeHijackState, 0x823CA9D0 RagdollController, 0x823CAC80 Suspect, 0x823CAE38 RtFactionZone, 0x823CAF90 RtRibbon, 0x823CB0E8 RtSpeedLimit, 0x823CB240 RtTerrainChildren, 0x823CB638 RtGenericLOD, 0x823CB790 RtGenericLODProxy.
