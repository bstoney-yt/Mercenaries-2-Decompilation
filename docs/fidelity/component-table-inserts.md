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

## Every function (address and table)

**Typed inserts (`CompTable_<Name>_Insert`)**: 0x823D39B0 BoneCtrlPhysicsActor, 0x823D3A18 PhysicsPropertyFakeContinuous, 0x823D3A80 PhysicsPropertyUncrushable, 0x823D3AE8 PhysicsPropertyGravityScaler, 0x823D3B50 _PropPhysics, 0x823D3BB8 _DebrisPhysics, 0x823D3C20 _BoatPhysics, 0x823D3C88 _HumanPhysics, 0x823D3CF0 _CarPhysicsV2, 0x823D3D58 _TankPhysics, 0x823D3DC0 _HelicopterPhysics, 0x823D3E28 _HelicopterPhysicsAi, 0x823D3E90 _JetPhysics, 0x823D3EF8 _BuildingPhysics, 0x823D3F60 TinyGeometryObject, 0x823D3FC8 _CollapsePhysics, 0x823D4030 Winch, 0x823D4098 Rope, 0x823D4100 Buoyancy, 0x823D4168 ExplosionFudge, 0x823D41D0 WeaponRecoilVehicle, 0x823D4238 WeaponBarrel, 0x823D42A0 WeaponProjectileBase, 0x823D4308 AiSkill, 0x823D4370 AiHelicopter, 0x823D43D8 AiDriving, 0x823D4440 WeaponThrown, 0x823D44A8 WeaponTrigger, 0x823D4510 WeaponUI, 0x823D4578 WeaponScope, 0x823D45E0 ControllerVelocity, 0x823D4648 ProjectilePhysics, 0x823D46B0 FlightNoise, 0x823D4718 TriggerOnTimer, 0x823D4780 TimerResponse, 0x823D47E8 HumanAnimationSystem, 0x823D4850 HumanAnimationSet, 0x823D48B8 VehicleAnimationSet, 0x823D4920 Equipment, 0x823D4988 CameraCarPreset, 0x823D49F0 CameraShake, 0x823D4A58 HumanCameraModifier, 0x823D4AC0 ControllerPlayer, 0x823D4B28 ControllerVehicle, 0x823D4B90 ControllerCar, 0x823D4BF8 ControllerBoat, 0x823D4C60 ControllerTank, 0x823D4CC8 ControllerLW, 0x823D4D30 ControllerHelicopter, 0x823D4D98 ControllerLadder, 0x823D4E00 AiBehavior, 0x823D4E68 Anchor, 0x823D4ED0 Perception, 0x823D4F38 StimulusModifier, 0x823D4FA0 Target, 0x823D5008 Alarm, 0x823D5070 SocialUse, 0x823D50D8 SkirmishZone, 0x823D5140 SkirmishSpawnList, 0x823D51A8 FactionMarker, 0x823D5210 VehicleDisguiseScale, 0x823D5278 FactionZone, 0x823D52E0 AiWaterZone, 0x823D5348 LandingZone, 0x823D53B0 CashValue, 0x823D5418 LocalizedName, 0x823D5480 FactionValue, 0x823D54E8 SeatParameters, 0x823D5550 EntranceParameters, 0x823D55B8 StateMachine, 0x823D5620 IntersectionToIntersection, 0x823D5688 LaneZeroDirection, 0x823D56F0 PointLocation, 0x823D5758 PopulationDensity, 0x823D57C0 DangerousBuilding, 0x823D5828 PopulationDynamicRoad, 0x823D5890 PopulationFlow, 0x823D58F8 LineRegion, 0x823D5960 BoundaryData, 0x823D59C8 PathData, 0x823D5A30 ObjectScript, 0x823D5A98 BuildingDestruction, 0x823D5B00 ParticleEmitter, 0x823D5B68 HumanInventory, 0x823D5BD0 ObjectMaterial, 0x823D5C38 SoundRuinKey, 0x823D5CA0 DamageKey, 0x823D5D08 TerrainKey, 0x823D5D70 SoundAmbience, 0x823D5DD8 SoundInterior, 0x823D5E40 MusicSource, 0x823D5EA8 MusicRegion, 0x823D5F10 MeleeCombatant, 0x823D5F78 TickDamage, 0x823D5FE0 BlobShadow, 0x823D6048 Flammable, 0x823D60B0 Ignitor, 0x823D6118 ObjectHint, 0x823D6180 WeaponHint, 0x823D61E8 RedEffectComponent, 0x823D6250 EffectTemplate, 0x823D62B8 EffectAiOccluder, 0x823D6320 LightAnimation, 0x823D6388 FlareObject, 0x823D63F0 ColorAnimation, 0x823D6458 ScaleAnimation, 0x823D64C0 Sticky, 0x823D6528 HomingProjectile, 0x823D6590 ModelMixerProfile, 0x823D65F8 DisableDecals, 0x823D6660 Disable3DDecals, 0x823D66C8 GrappleParameters, 0x823D6730 Ribbon, 0x823D6798 SpeedLimit, 0x823D6800 MassiveComponent, 0x823D6868 Crusher, 0x823D68D0 ScrubObject, 0x823D6938 TerrainObject, 0x823D6A08 TerrainFade, 0x823D6A70 LowResTerrainObject, 0x823D6AD8 NetCategoryInfo, 0x823D6B40 RuntimeWeaponProjectile, 0x823D6BA8 RuntimeAlternatingFire, 0x823D6C78 RuntimeVelocity, 0x823D6D48 RuntimeExplosion, 0x823D6E18 RuntimeSoundEffect, 0x823D6EE8 RuntimeSoundAmbience, 0x823D6FB8 RuntimeMusicRegion, 0x823D70F0 RuntimeScrub, 0x823D7158 RuntimeHeadLookAt, 0x823D71C0 RuntimeIgnitor, 0x823D7290 RuntimeLayerId, 0x823D7360 RuntimeHomingWeapon, 0x823D7430 RuntimeHomingTarget, 0x823D7498 RuntimeLaserDesignator, 0x823D7568 RuntimeVehicleInventory, 0x823D7638 PhysicsActorWinch, 0x823D7708 PhysicsActorRagdoll, 0x823D77D8 RTHuman, 0x823D78A8 RtVFX, 0x823D7978 RtLightAnimation, 0x823D7A48 RtColorAnimation, 0x823D7B18 RtScaleAnimation, 0x823D7BE8 RtFlowControl, 0x823D7CB8 RtLivingWorld, 0x823D7D88 RuntimeTerrainBound, 0x823D7E58 ControlBinding, 0x823D7F28 BoneControllerRuntime, 0x823D7F90 RtCoverHint.

**Typed erases (`CompTable_<Name>_Erase`)**: 0x823D69A0 TerrainObject, 0x823D6C10 RuntimeAlternatingFire, 0x823D6CE0 RuntimeVelocity, 0x823D6DB0 RuntimeSoundRuinKey, 0x823D6E80 RuntimeSoundEffect, 0x823D6F50 RuntimeSoundAmbience, 0x823D7020 RuntimeMusicRegion, 0x823D7088 RuntimeOwnerGuid, 0x823D7228 RuntimeIgnitor, 0x823D72F8 RuntimeLayerId, 0x823D73C8 RuntimeHomingWeapon, 0x823D7500 RuntimeLaserDesignator, 0x823D75D0 RuntimeMassiveSubscriber, 0x823D76A0 PhysicsActorWinch, 0x823D7770 PhysicsActorRagdoll, 0x823D7840 RTHuman, 0x823D7910 RtVFX, 0x823D79E0 RtLightAnimation, 0x823D7AB0 RtColorAnimation, 0x823D7B80 RtScaleAnimation, 0x823D7C50 RtFlowControl, 0x823D7D20 RtLivingWorld, 0x823D7DF0 RuntimeTerrainBound, 0x823D7EC0 ControlBinding, 0x823D7FF8 RtCoverHint.

**Keyed table destructors (`CompTableKeyed_<Name>_Destroy`)**: 0x823D0138 RedEffectTweak, 0x823D0208 EffectModel, 0x823D0438 OSMParameter, 0x823D04B0 OSMStateParameter, 0x823D0528 ConstraintLink, 0x823D05A0 DamageChunks, 0x823D06C8 BuildingCollapseAnim, 0x823D07F0 MaterialEmitter, 0x823D0868 AtmosphereBase, 0x823D0990 DisableMaterialEffect, 0x823D0A08 DisableDamageEffect, 0x823D0B88 EffectVelocityControl, 0x823D0CB0 VehiclePart, 0x823D0D28 GenericLOD, 0x823D1008 83656008, 0x823D1080 83656084, 0x823D10F8 83656100, 0x823D1220 83656260, 0x823D1870 836568D0, 0x823D18E8 8365694C, 0x823D19B8 83656A14, 0x823D1A30 83656A90, 0x823D1B00 83656B58, 0x823D1DE0 83656DE8, 0x823D20C0 83657078, 0x823D2138 836570F4, 0x823D23C0 836573D0, 0x823D2750 836576F8, 0x823D28D0 83657858, 0x823D29A0 83657920, 0x823D2BD0 83657B18, 0x823D2C48 83657B94, 0x823D2CC0 83657C14, 0x823D2E40 83657D78, 0x823D3018 83657F28, 0x823D3090 83657FA8, 0x823D3160 836580C4, 0x823D32E0 836582A0, 0x823D3358 83658320, 0x823D3740 83658698.

**Builder**: 0x823D3868 SceneObject.

## Still open

- Which components the 26 keyed tables known only by their global hold.
- What reads the change count (+0x48).
