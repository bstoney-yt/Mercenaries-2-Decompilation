# Components: the object component tables and how layers fill them

How the 360 program stores the per-object data that the levels place
(physics settings, seats, links, health, labels and about two hundred
more), and how it reads that data from the entity layers and the template
database in `vz.wad`. Addresses are in the Xbox 360 program (base
0x82000000). Everything is described in our own words; no decompiler output
is reproduced. Evidence labels are from [README.md](README.md). Names in
`code font` are the names now given to these functions in the project's
Ghidra database (2026-12-02).

The layer container format itself is parsed by
`crates/m2-assets/src/layer.rs`; this page explains what the engine does
with it.

## Summary

- Every data component has **one table** in memory, a record store keyed by
  object. 232 tables are **named** (they carry the component's name and
  record size) and 102 are **keyed** (built by a second constructor).
- At start-up a **registry** gives each component three things, looked up
  by the hash of its name: a **loader** (copies one record from a layer into
  the table), the **schema version** the loader expects, and a **slow
  reader** (reads one record field by field through the layer's schema).
- The **layer reader** reads each `COMP` block of a layer. When the table's
  version equals the registered one it hands each raw record to the loader;
  otherwise it goes through the slow reader. `info`'s flag bit 0 means every
  record carries one extra `u32`.
- **Measured on the shipped data:** every one of the 204 registered
  components that has tables in `vz.wad` was written at exactly the version
  the 360 code registers, so the shipped game always takes the fast path.
  The port can therefore read records with the fixed layouts and need not
  carry the field-by-field fallback for the retail data.

## The record store (Traced)

The store functions sit at 0x823D9xxx to 0x823DBxxx:

| Function | Name | What it does |
|---|---|---|
| 0x823D9AC8 | `CompStore_CtorKeyed` | Builds a keyed table from (record size, flags). |
| 0x823D9E10 | `CompStore_Insert` | Adds a record: (table, key, second key, id, record). The loaders call it. |
| 0x823DA3C8, 0x823DA330 | `CompStore_Get`, `CompStore_GetKeyed` | Returns an object's record. |
| 0x823DA4F8 | `CompStore_Remove` | Removes an object's record. |
| 0x823DAF68, 0x823DB8F0 | `CompStore_Find`, `CompStore_FindKeyed` | Finds a record by key. |
| 0x823DAB38, 0x823DAC60 | `CompStore_IterBegin`, `CompStore_IterNext` | Walks every record in a table. |
| 0x823DBC28 | `CompStore_Register` | Adds a table to the list of tables. |

The keyed tables index their records with an open hash whose virtual table
is 0x823D9520 (Traced). Each component's table is a global between
0x83651000 and 0x83658000; the table under "Table (init)" below gives the
global and the function that builds it.

## The registry (Traced)

`CompRegistry_Init` (0x823DBFF0) runs once. It calls
`CompRegistry_RegisterEnums` (0x823DC2B0), which registers the named
enumerations the schemas refer to (for example a boolean enum with
`False` = 0 and `True` = 1, and a direction enum with `Forward`, `Reverse`
and `Bidirectional`), and `CompRegistry_RegisterComponents` (0x823E0FC8),
which fills three maps keyed by the 360 hash of the component's name:

| Map | Holds |
|---|---|
| 0x83658B30 | the loader |
| 0x83658B58 | the schema version the loader expects |
| 0x83658B44 | the slow reader |

215 components are registered. `PointLocation` registers only a slow reader
(no loader and no version), so its tables are always read field by field.
`Name` and `Transform` are not registered: the layer reader handles them
itself (it tests for `Transform`'s hash, 0x753EB623, Traced; how `Name` is
stored is Open).

## The layer reader (Traced)

`Layer_ReadComponentTables` (0x823E6AB8) walks a layer's `COMP` blocks.
For each one it reads `info` (name, name hash, schema version, record
count, flags), then:

1. Looks up the hash in the version map. If the table's version equals the
   registered one, each record in `data` is passed as it is to the
   component's loader.
2. Otherwise each record is read through the slow reader, which walks the
   table's `schm` fields (type, name hash, offset, bit shift, bit width) and
   fills the current record layout, leaving fields the old schema lacks at
   their defaults.
3. If `info`'s flags have bit 0 set, each record in `data` is followed by
   one extra `u32`, which is passed to the loader along with the record.

The eight components with flag bit 0 in the shipped data are all links
between objects: `DestructionLink`, `EntranceLink`, `EquipmentLink`,
`PhysicalLink`, `Relationship`, `RiderLink`, `SeatLink` and
`SquadUnitLink`. **Inferred:** the extra word identifies the other end of
the link; the loaders' use of it was not traced.

`m2-assets` now names the two `info` words `version` and `flags` (they were
`unk_info_0x04` and `unk_info_0x0c`).

## Measurement on the shipped data (From samples)

Measured with `cargo run --release -p m2-assets --example components --
<install dir>\data\vz.wad`, which tallies every layer and the template
database, then compared with the registry's versions:

| Result | Components | Tables | Records |
|---|---|---|---|
| Version equals the registered one | 204 | 3,206 | 60,761 |
| Not registered (`Name`, `Transform`) | 2 | 1,829 | 208,724 |
| Slow reader only (`PointLocation`) | 1 | 19 | 64 |
| Registered version differs | **0** | 0 | 0 |

Every component has one version and one record size across all its
tables. The `CHDR` words are `0x00380000, 2` in all 923 entity layers and
`0x00330000, 1` in the one template database (Open: what the engine does
with them).

Ten registered components have no table anywhere in `vz.wad`:
`AiWaterZone`, `BoneCtrlJostle`, `Carryable`, `CircleRegion`,
`ConstraintLink`, `ControllerVehicle`, `DrivingKey`, `ParticleEmitter`,
`SkirmishSpawnList`, `SoundRuinKey`. They are filled at run time or not at
all.

## Every component

"Version" is the registered schema version. "Data record" is the record
size the shipped tables' schema gives. "Code users" is the number of
functions that read the component's table, from the call graph. Function
names given in Ghidra: loaders `Comp_Load_<Name>`, slow readers
`Comp_ReadSlow_<Name>`, table builders `CompTable_Init_<Name>` and
`CompTable_InitKeyed_<Name>`, except where an earlier round had already
named the function.

| Component | Hash | Version | Loader | Slow reader | Table (init) | Data record | Tables / records in vz.wad | Code users |
|---|---|---|---|---|---|---|---|---|
| `_BoatPhysics` | 0xD05CF17D | 0x55 | 0x823A0D28 | 0x823EA868 | 0x83651C48 (0x823A99D0) | 0x114 | 1 / 27 | 11 |
| `_BuildingPhysics` | 0x75C70083 | 0x52 | 0x823A1040 | 0x823EC488 | 0x83651ED8 (0x823AA8A8) | 0x8 | 2 / 62 | 8 |
| `_CarPhysicsV2` | 0xD1DE7E4D | 0x66 | 0x823A0DF8 | 0x823EB210 | 0x83651CE0 (0x823A9D60) | 0x18c | 1 / 107 | 12 |
| `_CarWheel` | 0x2A98060F | 0x51 | 0x823A0E58 | 0x823EBAF8 | 0x83651D2C (0x82907038) | 0x14 | 1 / 214 | 4 |
| `_CollapsePhysics` | 0x2119DCE4 | 0x4f | 0x823A1100 | 0x823F2318 | 0x83651F70 (0x823AAC18) | 0x4 | 1 / 1 | 5 |
| `_DebrisPhysics` | 0x3E1EF7C4 | 0x51 | 0x823A0CC8 | 0x823EA790 | 0x83651BFC (0x823A9810) | 0xc | 1 / 42 | 8 |
| `_HelicopterPhysics` | 0x493E1D4E | 0x55 | 0x823A0F20 | 0x823EBFA0 | 0x83651DF4 (0x823AA380) | 0x58 | 1 / 21 | 9 |
| `_HelicopterPhysicsAi` | 0x95C0E57C | 0x55 | 0x823A0F80 | 0x823EC220 | 0x83651E40 (0x823AA538) | 0x54 | 1 / 12 | 7 |
| `_HumanPhysics` | 0x73790892 | 0x5d | 0x823A0D98 | 0x823EAE98 | 0x83651C94 (0x823A9BA0) | 0x84 | 2 / 8 | 23 |
| `_JetPhysics` | 0xC0AEF1E0 | 0x51 | 0x823A0FE0 | 0x823EBF10 | 0x83651E8C (0x823AA6F0) | 0x4 | 1 / 1 | 7 |
| `_PropPhysics` | 0xB03943A2 | 0x51 | 0x823A0C68 | 0x823EA6B0 | 0x83651BB0 (0x823A9658) | 0x10 | 5 / 314 | 10 |
| `_TankPhysics` | 0x537E1C8F | 0x51 | 0x823A0EC0 | 0x823EBBE8 | 0x83651DA8 (0x823AA1C0) | 0x78 | 2 / 30 | 9 |
| `Ai` | 0xFB31F1EF | 0x5b | 0x823A2960 | 0x823ED6A0 | 0x83653598 (0x823B22A8) | 0x30 | 187 / 1088 | 15 |
| `AiBehavior` | 0xDECD8889 | 0x5 | 0x823A29C0 | 0x823ED840 | 0x836535E4 (0x823B2450) | 0x30 | 65 / 156 | 5 |
| `AiDriving` | 0x67AB955C | 0x1 | 0x823A1858 | 0x823EF338 | 0x83652604 (0x823ACD78) | 0x8 | 2 / 4 | 5 |
| `AiHelicopter` | 0x78EB1ADC | 0x55 | 0x823A17F8 | 0x823EF200 | 0x836525B8 (0x823ACBC0) | 0x24 | 2 / 2 | 7 |
| `AiHintNode` | 0xBE4DDF50 | 0x1 | 0x823A3010 | 0x823EE6A0 | 0x83653B38 (0x82908780) | 0xc | 1 / 42 | 4 |
| `AiPatrol` | 0xB0CA290D | 0x6 | 0x823A1798 | 0x823EF0F0 | 0x8365256C (0x823ACA08) | 0x18 | 207 / 1148 | 8 |
| `AiSkill` | 0xEBA09B1A | 0x51 | 0x823A1738 | 0x823EF060 | 0x83652520 (0x823AC850) | 0x4 | 1 / 6 | 4 |
| `AiWaterZone` | 0xDF6533DE | 0x1 | 0x823A30D8 | 0x823EE7E8 | 0x83653C00 (0x823B4560) |  | none | 5 |
| `Alarm` | 0xBE65FDD0 | 0x2 | 0x823A2C00 | 0x823EDE80 | 0x836537AC (0x823B2E90) | 0x4 | 5 / 18 | 6 |
| `Anchor` | 0xFA55F6BA | 0x1 | 0x823A2A20 | 0x823ED9D8 | 0x83653630 (0x823B2608) | 0x10 | 197 / 1137 | 5 |
| `AnimationResponse` | 0x4E2B6C54 | 0x52 | 0x823A2128 | 0x823ED5B0 | 0x83652DAC (0x82907CF8) | 0x14 | 1 / 73 | 11 |
| `Association` | 0x3B3CF882 | 0x4f | 0x823A2E58 | 0x823EE2B0 | 0x836539A4 (0x82908648) | 0x4 | 32 / 104 | 11 |
| `AtmosphereBase` | 0xB8D2B506 | 0x61 | 0x823A4FC0 | 0x823F6088 | 0x836558F8 (0x82909EB8) | 0x2e4 | 5 / 81 | 7 |
| `BlobShadow` | 0x40349618 | 0x6 | 0x823A44E0 | 0x823F4680 | 0x83654EC8 (0x823BAD18) | 0x24 | 1 / 105 | 7 |
| `BoneCtrlFakeWheel` | 0x31F592F4 | 0x51 | 0x823A06E0 | 0x823E9390 | 0x836515D8 (0x82906A60) | 0x18 | 1 / 262 | 10 |
| `BoneCtrlJostle` | 0xF328AA09 | 0x4f | 0x823A0950 | 0x823E9EC8 | 0x836518C0 (0x82906CD0) |  | none | 5 |
| `BoneCtrlLocalRotation` | 0xA2B8C2AF | 0x52 | 0x823A07B0 | 0x823E9778 | 0x836516D0 (0x82906B30) | 0x24 | 1 / 70 | 7 |
| `BoneCtrlLocalTranslation` | 0x99BA2DF2 | 0x52 | 0x823A0818 | 0x823E98B0 | 0x8365174C (0x82906B98) | 0x28 | 1 / 1 | 5 |
| `BoneCtrlLookAt` | 0xD7AA0796 | 0x51 | 0x823A0610 | 0x823E9498 | 0x836514E0 (0x82906990) | 0x10 | 1 / 111 | 6 |
| `BoneCtrlPhysicsActor` | 0x1AFAED2A | 0x50 | 0x823A0A20 | 0x823EA278 | 0x836519B8 (0x823A8B78) | 0x4 | 1 / 41 | 6 |
| `BoneCtrlRotationCopy` | 0x530F1DF9 | 0x51 | 0x823A0678 | 0x823E9568 | 0x8365155C (0x829069F8) | 0x1c | 1 / 15 | 6 |
| `BoneCtrlStrapOn` | 0x64E7D6F9 | 0x51 | 0x823A08E8 | 0x823E9BD0 | 0x83651844 (0x82906C68) | 0x8c | 1 / 130 | 7 |
| `BoneCtrlTentacle` | 0x69567E62 | 0x53 | 0x823A0880 | 0x823E99F8 | 0x836517C8 (0x82906C00) | 0x38 | 1 / 3 | 5 |
| `BoneCtrlWind` | 0x5A24921A | 0x2 | 0x823A09B8 | 0x823EA0F8 | 0x8365193C (0x82906D38) | 0x30 | 1 / 50 | 5 |
| `BoundaryData` | 0x5A59763F | 0x16 | 0x823A3C70 | 0x823F2190 | 0x836546D4 (0x823B7FE8) | 0x4 | 1 / 2 | 6 |
| `BuildingCollapseAnim` | 0x57F0BC07 | 0x50 | 0x823A4E30 | 0x823F5DD0 | 0x83655768 (0x82909D78) | 0x18 | 1 / 41 | 5 |
| `BuildingDestruction` | 0x17A5555B | 0x4f | 0x823A3D30 | 0x823F3600 | 0x836547B8 (0x823B8510) | 0x18 | 1 / 1 | 5 |
| `Buoyancy` | 0xB9659F7B | 0x4f | 0x823A1498 | 0x823ECED0 | 0x8365230C (0x823ABFB0) | 0x14 | 51 / 70 | 5 |
| `CameraCarPreset` | 0x5D1F87EF | 0x51 | 0x823A2190 | 0x823F0548 | 0x83652E28 (0x823AF970) | 0x50 | 1 / 84 | 6 |
| `CameraCarPresetLink` | 0x773B1B9B | 0x4f | 0x823A21F0 | 0x823F04A0 | 0x83652E74 (0x82907D98) | 0x8 | 1 / 223 | 5 |
| `CameraHelicopter` | 0x9479F2E3 | 0x5c | 0x823A2258 | 0x823F0760 | 0x83652EF0 (0x82907E00) | 0x50 | 1 / 35 | 5 |
| `CameraShake` | 0x412D1576 | 0x4f | 0x823A2390 | 0x823F0E08 | 0x83653064 (0x823B05B0) | 0x10 | 1 / 64 | 8 |
| `CameraTank` | 0xCB5AC0E4 | 0x5c | 0x823A2328 | 0x823F0C18 | 0x83652FE8 (0x82907ED0) | 0x40 | 1 / 32 | 4 |
| `CameraTurret` | 0xBC68F146 | 0x5d | 0x823A22C0 | 0x823F0998 | 0x83652F6C (0x82907E68) | 0x60 | 3 / 97 | 4 |
| `Carryable` | 0x712AF756 | 0x4f | 0x823A4EF8 | 0x823F6010 | 0x83655830 (0x823BDFC8) |  | none | 10 |
| `CashValue` | 0x564990C3 | 0x45 | 0x823A3200 | 0x823EE9A8 | 0x83653D14 (0x823B4B70) | 0x4 | 1 / 28 | 5 |
| `ChatterSet` | 0x949A1E44 | 0x4f | 0x823A2CC0 | 0x823EDFF8 | 0x83653844 (0x823B3200) | 0x4 | 2 / 53 | 9 |
| `CircleRegion` | 0x6691B221 | 0x4f | 0x823A3BB0 | 0x823F2438 | 0x8365463C (0x823B7C78) |  | none | 11 |
| `ColorAnimation` | 0x2C9FB394 | 0x50 | 0x823A4A40 | 0x823F5900 | 0x836553B0 (0x823BC890) | 0xc | 1 / 1 | 6 |
| `ConnectPoint` | 0xFFF58A2D | 0x50 | 0x823A13D0 | 0x823ECC70 | 0x83652244 (0x82907438) | 0x8 | 1 / 44 | 5 |
| `ConstraintLink` | 0x5C694EE8 | 0x51 | 0x823A4C30 | 0x823E90D0 | 0x8365558C (0x82909C00) |  | none | 5 |
| `ControllerBoat` | 0x4F89A7C7 | 0x4f | 0x823A2570 | 0x823F1258 | 0x836531E0 (0x823B0E40) | 0x4 | 1 / 22 | 10 |
| `ControllerCar` | 0xEEEA744D | 0x4f | 0x823A2510 | 0x823F11D0 | 0x83653194 (0x823B0C88) | 0x4 | 1 / 25 | 9 |
| `ControllerHelicopter` | 0x495A0CEA | 0x4f | 0x823A2840 | 0x823F1640 | 0x836534B4 (0x823B1DE0) | 0x4 | 1 / 20 | 10 |
| `ControllerLadder` | 0x964E010D | 0x1 | 0x823A28A0 | 0x823F1750 | 0x83653500 (0x823B1F98) | 0x4 | 1 / 23 | 9 |
| `ControllerLW` | 0x1BB0A5BE | 0x4f | 0x823A2630 | 0x823F16C8 | 0x83653278 (0x823B11B8) | 0x4 | 1 / 8 | 10 |
| `ControllerPlayer` | 0x6CA511B2 | 0x51 | 0x823A2450 | 0x823F1090 | 0x836530FC (0x823B0918) | 0xc | 1 / 4 | 9 |
| `ControllerTank` | 0x55BC62BD | 0x50 | 0x823A25D0 | 0x823F12E0 | 0x8365322C (0x823B1000) | 0x4 | 1 / 10 | 10 |
| `ControllerTurret` | 0x25A79C5B | 0x50 | 0x823A2690 | 0x823F1368 | 0x836532C4 (0x829080F8) | 0x8 | 1 / 146 | 8 |
| `ControllerVehicle` | 0xBFB1AECB | 0x4f | 0x823A24B0 | 0x823F1148 | 0x83653148 (0x823B0AD0) |  | none | 5 |
| `ControllerVelocity` | 0xD61C71B4 | 0x4f | 0x823A1BD8 | 0x823EFB30 | 0x83652910 (0x823ADCE8) | 0x18 | 1 / 81 | 16 |
| `ControllerWeapon` | 0x0CAE3C35 | 0x52 | 0x823A2708 | 0x823F1598 | 0x83653340 (0x82908160) | 0xc | 1 / 165 | 26 |
| `CoverHintOffset` | 0xE7375904 | 0x3 | 0x823A2F48 | 0x823EE3F0 | 0x83653A70 (0x829086E0) | 0x40 | 2 / 63 | 6 |
| `Crusher` | 0x24463D8B | 0x4f | 0x823A53A0 | 0x823F77E0 | 0x83655CB0 (0x823BF880) | 0x4 | 1 / 16 | 6 |
| `DamageChunks` | 0x73839D40 | 0x53 | 0x823A4CA8 | 0x823F5C78 | 0x83655608 (0x82909C68) | 0x28 | 1 / 19 | 5 |
| `DamageKey` | 0xEF41976F | 0x3 | 0x823A4118 | 0x823F3D18 | 0x83654BA0 (0x823B9AC8) | 0x4 | 1 / 141 | 9 |
| `DangerousBuilding` | 0x543977F7 | 0x1 | 0x823A39C0 | 0x823F2FC8 | 0x83654460 (0x823B7230) | 0x4 | 47 / 240 | 9 |
| `DebrisEffect` | 0x4EC11797 | 0x50 | 0x823A4540 | 0x823F4C58 | 0x83654F14 (0x829096F0) | 0x30 | 1 / 87 | 8 |
| `DestructionLink` | 0xBCE6FAD7 | 0x51 | 0x823A0530 | 0x823E9198 | 0x836513E8 (0x829068C0) | 0x10 | 154 / 2431 | 6 |
| `Disable3DDecals` | 0x69A0E0E4 | 0x4f | 0x823A5088 | 0x823F7070 | 0x836559C0 (0x823BE818) | 0x4 | 1 / 73 | 5 |
| `DisableDamageEffect` | 0x9FC02FAF | 0x4f | 0x823A5150 | 0x823F71E0 | 0x83655A88 (0x82909FF8) | 0x14 | 1 / 15 | 5 |
| `DisableDecals` | 0xFF4533E5 | 0x4f | 0x823A5028 | 0x823F6FF8 | 0x83655974 (0x823BE660) | 0x4 | 1 / 7 | 5 |
| `DisableMaterialEffect` | 0x5A6DB5B7 | 0x4f | 0x823A50E8 | 0x823F70E8 | 0x83655A0C (0x82909F90) | 0x14 | 1 / 3 | 5 |
| `Door` | 0x78CF19B9 | 0x51 | 0x823A1298 | 0x823ECA18 | 0x836520D0 (0x82907300) | 0x28 | 2 / 309 | 8 |
| `DoorCoupling` | 0x64745818 | 0x51 | 0x823A1300 | 0x823ECB90 | 0x8365214C (0x82907368) | 0x10 | 1 / 54 | 4 |
| `DrivingKey` | 0x6BBE8E8F | 0x4 | 0x823A40B0 | 0x823F3C68 | 0x83654B24 (0x829093F0) |  | none | 3 |
| `EffectAiOccluder` | 0x20E89C9D | 0x50 | 0x823A48B8 | 0x823F5580 | 0x83655250 (0x823BC0E0) | 0x4 | 1 / 14 | 7 |
| `EffectModel` | 0x52DFAE51 | 0x51 | 0x823A4918 | 0x823F54C0 | 0x8365529C (0x829099B0) | 0xc | 1 / 47 | 5 |
| `EffectTemplate` | 0xABAA1F3C | 0x4f | 0x823A47F0 | 0x823F5448 | 0x83655188 (0x823BBC88) | 0x4 | 1 / 2 | 5 |
| `EffectVelocityControl` | 0x96D18CFE | 0x4f | 0x823A52D8 | 0x823F7640 | 0x83655BE8 (0x8290A108) | 0x18 | 1 / 268 | 5 |
| `EntranceLink` | 0x619FEE87 | 0x50 | 0x823A3408 | 0x823F1BF0 | 0x83653EC0 (0x82908A40) | 0xc | 1 / 733 | 11 |
| `EntranceParameters` | 0x70D05913 | 0x5d | 0x823A3480 | 0x823F1CA0 | 0x83653F3C (0x823B5788) | 0x1c | 1 / 141 | 41 |
| `EntranceToSeat` | 0xF7E8B25B | 0x51 | 0x823A34E0 | 0x823F1E50 | 0x83653F88 (0x82908AE0) | 0xc | 1 / 369 | 12 |
| `Equipment` | 0xDAB653E7 | 0x4f | 0x823A1FE8 | 0x823ED2A8 | 0x83652C68 (0x823AEFE0) | 0x20 | 1 / 53 | 33 |
| `EquipmentDock` | 0x95513516 | 0x52 | 0x823A2048 | 0x823ED3D0 | 0x83652CB4 (0x82907C28) | 0x1c | 1 / 19 | 7 |
| `EquipmentLink` | 0x094E7D13 | 0x50 | 0x823A20B0 | 0x823ED4E0 | 0x83652D30 (0x82907C90) | 0x10 | 7 / 217 | 11 |
| `ExplosionFudge` | 0x5AEABC23 | 0x4f | 0x823A14F8 | 0x823ECD18 | 0x83652358 (0x823AC168) | 0x4 | 1 / 37 | 6 |
| `Explosive` | 0xF74044BA | 0x53 | 0x823A1B78 | 0x823EF9F0 | 0x836528C4 (0x823A6210) | 0x24 | 1 / 84 | 9 |
| `FactionMarker` | 0x9B98CB09 | 0x4f | 0x823A2EE8 | 0x823EE368 | 0x83653A24 (0x823B3AF8) | 0x4 | 1 / 9 | 10 |
| `FactionValue` | 0x8BFC69D6 | 0x2 | 0x823A32C0 | 0x823EEAB8 | 0x83653DAC (0x823B4EE8) | 0x4 | 7 / 48 | 6 |
| `FactionZone` | 0x67267CC1 | 0x1 | 0x823A3078 | 0x823EE760 | 0x83653BB4 (0x823B43A8) | 0x4 | 11 / 11 | 6 |
| `Flammable` | 0xD930020E | 0x50 | 0x823A4610 | 0x823F4DD8 | 0x8365500C (0x823BB410) | 0x4 | 1 / 4 | 5 |
| `FlareObject` | 0x9F3EBFBA | 0x52 | 0x823A49E0 | 0x823F5768 | 0x83655364 (0x823BC6E0) | 0x40 | 1 / 3 | 8 |
| `FlightNoise` | 0x10ED85AF | 0x50 | 0x823A1C98 | 0x823F0050 | 0x836529A8 (0x823AE048) | 0x18 | 1 / 19 | 6 |
| `GenericLOD` | 0x7E5F1839 | 0x53 | 0x823A5468 | 0x823F7AA8 | 0x83655D78 (0x8290A248) | 0x10 | 1 / 53 | 5 |
| `GrappleParameters` | 0x6AC5EE26 | 0x2 | 0x823A51B8 | 0x823F72D8 | 0x83655B04 (0x823BEF10) | 0x1c | 1 / 1 | 6 |
| `Health` | 0x06BE1ABF | 0x51 | 0x823A0458 | 0x823E8F18 | 0x83651320 (0x823A67B0) | 0x8 | 1 / 475 | 18 |
| `HibernationControl` | 0xE18AFD65 | 0x53 | 0x823A2900 | 0x823F17D8 | 0x8365354C (0x823B2150) | 0x6 | 330 / 5491 | 31 |
| `HomingProjectile` | 0xE81B2874 | 0x4f | 0x823A4D70 | 0x823EFD40 | 0x836556D0 (0x823BD810) | 0xc | 1 / 12 | 7 |
| `HomingTarget` | 0xB9EA3B32 | 0x50 | 0x823A4DD0 | 0x823EFE10 | 0x8365571C (0x823BD9C8) | 0x10 | 1 / 65 | 9 |
| `HomingWeapon` | 0x1A4DB6ED | 0x51 | 0x823A4D10 | 0x823EFC38 | 0x83655684 (0x823A5DB0) | 0x18 | 1 / 8 | 10 |
| `HumanAnimationSet` | 0xE8F41716 | 0x50 | 0x823A1F08 | 0x823ED168 | 0x83652BD0 (0x823AEC68) | 0x8 | 1 / 48 | 8 |
| `HumanAnimationSystem` | 0x27A3C8A9 | 0x52 | 0x823A1E98 | 0x823ECFC8 | 0x83652B84 (0x823AEAB0) | 0x34 | 1 / 41 | 17 |
| `HumanCameraModifier` | 0x212FFCB2 | 0x52 | 0x823A23F0 | 0x823F0EE0 | 0x836530B0 (0x823B0758) | 0x38 | 1 / 21 | 5 |
| `HumanInventory` | 0xE672296C | 0x50 | 0x823A3DF0 | 0x823F37C8 | 0x83654850 (0x823B8880) | 0x1c | 1 / 1 | 4 |
| `Ignitor` | 0x37C12455 | 0x51 | 0x823A4670 | 0x823F4E50 | 0x83655058 (0x823BB5C8) | 0xc | 1 / 8 | 6 |
| `InitialVelocity` | 0x6537A65A | 0x4f | 0x823A0A80 | 0x823EA300 | 0x83651A04 (0x823A8D30) | 0x30 | 1 / 6 | 12 |
| `IntersectionToIntersection` | 0xEB6DE962 | 0x4f | 0x823A37E0 | 0x823F2B00 | 0x83654298 (0x823B67E8) | 0x8 | 13 / 203 | 6 |
| `Label` | 0x06DA8775 | 0x51 | 0x823A3138 | 0x823EE878 | 0x83653C4C (0x82908858) | 0x4 | 273 / 1888 | 44 |
| `LandingZone` | 0x2A20B640 | 0x4f | 0x823A31A0 | 0x823EE908 | 0x83653CC8 (0x823B49B8) | 0x8 | 3 / 50 | 5 |
| `LaneData` | 0x6A08E327 | 0x55 | 0x823A3840 | 0x823F2C30 | 0x836542E4 (0x823B69A0) | 0x40 | 11 / 305 | 20 |
| `LaneZeroDirection` | 0x7CF73564 | 0x14 | 0x823A38A0 | 0x823F2BA0 | 0x83654330 (0x823B6B58) | 0x4 | 14 / 131 | 7 |
| `LightAnimation` | 0xBD5349F7 | 0x50 | 0x823A4980 | 0x823F5608 | 0x83655318 (0x823BC538) | 0x2c | 1 / 36 | 7 |
| `LightObject` | 0x97E8EE92 | 0x0 | 0x823A5650 | 0x823F4968 | 0x83655F24 (0x823C05D0) | 0x34 | 48 / 1482 | 9 |
| `LineRegion` | 0x6310807F | 0x4f | 0x823A3C10 | 0x823F24C8 | 0x83654688 (0x823B7E30) | 0x4 | 173 / 625 | 25 |
| `LocalizedName` | 0xA49AFEC1 | 0x1 | 0x823A3260 | 0x823EEA30 | 0x83653D60 (0x823B4D30) | 0x4 | 14 / 787 | 10 |
| `LowResTerrainObject` | 0x2D8D2435 | 0x1 | 0x823A56B0 | 0x823F4838 | 0x83655F70 (0x823C0778) | 0x8 | 2 / 401 | 13 |
| `MassiveComponent` | 0xF482C286 | 0x1 | 0x823A5340 | 0x823F7748 | 0x83655C64 (0x823BF6C8) | 0x4 | 1 / 13 | 6 |
| `MaterialCtrlTankTread` | 0xDCB942BF | 0x51 | 0x823A0748 | 0x823E9680 | 0x83651654 (0x82906AC8) | 0x18 | 1 / 33 | 5 |
| `MaterialEmitter` | 0x8B80E30C | 0x4f | 0x823A4F58 | 0x823F5F68 | 0x8365587C (0x82909E50) | 0x8 | 1 / 1 | 3 |
| `MaterialMapping` | 0x49F0D0EC | 0x51 | 0x823A3EB0 | 0x823F3918 | 0x836548E8 (0x82909218) | 0x8 | 4 / 87 | 4 |
| `MeleeCombatant` | 0xBF438E92 | 0x51 | 0x823A43B8 | 0x823F43D8 | 0x83654DB4 (0x823BA708) | 0x28 | 1 / 6 | 11 |
| `ModelMixerProfile` | 0x1611C502 | 0x4f | 0x823A4E98 | 0x823F5EE0 | 0x836557E4 (0x823BDE10) | 0x4 | 1 / 125 | 5 |
| `ModelName` | 0x5CF81991 | 0x0 | 0x823A0328 |  | 0x836511A4 (0x829066F8) | 0x4 | 347 / 3544 | 70 |
| `ModifierKey` | 0x99C2B81F | 0x4 | 0x823A3F18 | 0x823F39C8 | 0x83654964 (0x82909280) | 0x8 | 88 / 1878 | 7 |
| `MusicRegion` | 0x79DCBE56 | 0x1 | 0x823A4358 | 0x823F4168 | 0x83654D68 (0x823BA550) | 0x4 | 1 / 35 | 8 |
| `MusicSource` | 0xB52A3A81 | 0x1 | 0x823A42F8 | 0x823F40C8 | 0x83654D1C (0x823BA398) | 0x8 | 8 / 55 | 8 |
| `NetCategoryInfo` | 0x99CDCA52 | 0x1 | 0x823A5710 | 0x823F7948 | 0x83655FBC (0x823C0930) | 0x10 | 1 / 2750 | 7 |
| `NodeHealth` | 0xFEA92137 | 0x51 | 0x823A4478 | 0x823F41F0 | 0x83654E4C (0x82909650) | 0x18 | 1 / 3242 | 6 |
| `ObjectHint` | 0x2A390A27 | 0x4f | 0x823A46D0 | 0x823F5128 | 0x836550A4 (0x823BB770) | 0xc | 3 / 21 | 7 |
| `ObjectMaterial` | 0xC1F1F72F | 0x4f | 0x823A3E50 | 0x823F3888 | 0x8365489C (0x823B8A38) | 0x4 | 4 / 19 | 5 |
| `ObjectScript` | 0xD81512A1 | 0x4f | 0x823A3CD0 | 0x823F3560 | 0x8365476C (0x823B8358) | 0x8 | 45 / 568 | 23 |
| `OSMParameter` | 0xE60A85D9 | 0x4f | 0x823A4B60 | 0x823F5B28 | 0x83655494 (0x82909B30) | 0x8 | 1 / 175 | 5 |
| `OSMStateParameter` | 0x06613270 | 0x4f | 0x823A4BC8 | 0x823F5BD0 | 0x83655510 (0x82909B98) | 0x8 | 1 / 112 | 4 |
| `ParticleEmitter` | 0xE595AB2F | 0x4f | 0x823A3D90 | 0x823F3700 | 0x83654804 (0x823B86C8) |  | none | 5 |
| `ParticleKey` | 0x35EF2B84 | 0x6 | 0x823A3F80 | 0x823F3A78 | 0x836549E0 (0x829092E8) | 0x8 | 1 / 1760 | 5 |
| `Path` | 0xBCFE6314 | 0x0 | 0x823A0390 | 0x823F2550 | 0x83651224 (0x82906758) | 0x4 | 229 / 1399 | 17 |
| `Perception` | 0x3F6AB8F0 | 0x4f | 0x823A2A80 | 0x823EDB48 | 0x8365367C (0x823B27C0) | 0x14 | 7 / 33 | 6 |
| `PhysicalLink` | 0x7FBCE14E | 0x51 | 0x823A04B8 | 0x823E9000 | 0x8365136C (0x82906858) | 0x2c | 41 / 1869 | 8 |
| `PhysicsDefaultActivator` | 0x2E2659F0 | 0x51 | 0x823A1160 | 0x823EC6B0 | 0x83651FBC (0x823AADD0) | 0x1 | 2 / 29 | 6 |
| `PhysicsPropertyCrashable` | 0x367708CC | 0x51 | 0x823A0AE0 | 0x823EA438 | 0x83651A50 (0x82906E10) | 0xc | 1 / 169 | 4 |
| `PhysicsPropertyFakeContinuous` | 0x639F9491 | 0x50 | 0x823A0B48 | 0x823EA620 | 0x83651ACC (0x823A9130) | 0x4 | 1 / 2 | 5 |
| `PhysicsPropertyGravityScaler` | 0x841BA027 | 0x4f | 0x823A0C08 | 0x823EA500 | 0x83651B64 (0x823A94A0) | 0x4 | 6 / 150 | 5 |
| `PhysicsPropertyUncrushable` | 0xA61BD97B | 0x4f | 0x823A0BA8 | 0x823EA590 | 0x83651B18 (0x823A92E8) | 0x4 | 1 / 2 | 6 |
| `Pickup` | 0x8602E37D | 0x52 | 0x823A1E20 | 0x823F0388 | 0x83652B08 (0x82907AE0) | 0x1c | 1 / 119 | 16 |
| `PointLocation` | 0x60B7ABE0 |  |  | 0x823F2E18 | none | 0x24 | 19 / 64 | 0 |
| `PopulationDensity` | 0x6FA2F9D4 | 0x52 | 0x823A3960 | 0x823F2EB8 | 0x83654414 (0x823B7088) | 0x1c | 130 / 281 | 7 |
| `PopulationDynamicRoad` | 0xFFC5BAA5 | 0x4f | 0x823A3A88 | 0x823F3050 | 0x83654528 (0x823B7678) | 0xc | 1 / 17 | 11 |
| `PopulationFlow` | 0x322750EC | 0x51 | 0x823A3B50 | 0x823F3400 | 0x836545F0 (0x823B7AD0) | 0xc | 2 / 106 | 8 |
| `PopulationList` | 0x0699BE8C | 0x51 | 0x823A3AE8 | 0x823F34B8 | 0x83654574 (0x82908F80) | 0x8 | 2 / 1059 | 7 |
| `PopulationSimpleSpawner` | 0x00891D0A | 0x58 | 0x823A3A20 | 0x823F3110 | 0x836544AC (0x82908EE0) | 0x70 | 60 / 878 | 10 |
| `PoweredGate` | 0x997A8E5E | 0x1 | 0x823A1368 | 0x823EC958 | 0x836521C8 (0x829073D0) | 0xc | 2 / 23 | 5 |
| `ProjectilePhysics` | 0x11E6C283 | 0x57 | 0x823A1C38 | 0x823EFEF0 | 0x8365295C (0x823ADE90) | 0x28 | 1 / 74 | 16 |
| `RedEffectComponent` | 0x60A13E3E | 0x57 | 0x823A4790 | 0x823F51F0 | 0x8365513C (0x823BBAE0) | 0x38 | 1 / 538 | 10 |
| `RedEffectTweak` | 0xAFABFD0F | 0x2 | 0x823A4850 | 0x823F53A0 | 0x836551D4 (0x82909910) | 0x8 | 1 / 148 | 4 |
| `Relationship` | 0x321FEDC3 | 0x50 | 0x823A2DE0 | 0x823EE210 | 0x83653928 (0x829085E0) | 0x8 | 1 / 55 | 7 |
| `Ribbon` | 0x059B95B9 | 0x52 | 0x823A5218 | 0x823F7410 | 0x83655B50 (0x823BF0C8) | 0x2c | 1 / 11 | 7 |
| `Rider` | 0x03F7D697 | 0x50 | 0x823A35B0 | 0x823F1FF8 | 0x83654080 (0x82908BB0) | 0x8 | 72 / 1100 | 5 |
| `RiderLink` | 0x8C8A5803 | 0x50 | 0x823A3628 | 0x823F20A0 | 0x836540FC (0x82908C18) | 0x10 | 1 / 38 | 169 |
| `Road` | 0xEA0F3AA3 | 0x51 | 0x823A3718 | 0x823F2608 | 0x836541D0 (0x823B6398) | 0x28 | 33 / 3757 | 40 |
| `RoadIntersection` | 0x6FD048F4 | 0x2 | 0x823A54D0 | 0x823F2868 | 0x83655DF4 (0x823BFF68) | 0x7c | 43 / 1465 | 20 |
| `RoadIntersectionHint` | 0xCBA80A4B | 0x4f | 0x823A3778 | 0x823F2730 | 0x8365421C (0x82908CF0) | 0x1c | 1 / 12 | 5 |
| `Rope` | 0x330B1105 | 0x4f | 0x823A1438 | 0x823ECDA8 | 0x836522C0 (0x823ABDF0) | 0x1c | 1 / 1 | 5 |
| `Rotor` | 0x045CF1FB | 0x52 | 0x823A05A8 | 0x823E9270 | 0x83651464 (0x82906928) | 0x1c | 1 / 40 | 9 |
| `ScaleAnimation` | 0x60E3D029 | 0x51 | 0x823A4AA0 | 0x823F59C0 | 0x836553FC (0x823BCA38) | 0x10 | 1 / 4 | 6 |
| `ScrubObject` | 0xAB92C697 | 0x0 | 0x823A5530 | 0x823F47B0 | 0x83655E40 (0x823C0118) | 0x4 | 16 / 1060 | 13 |
| `SeatLink` | 0xECC4A256 | 0x51 | 0x823A3330 | 0x823F18D8 | 0x83653DF8 (0x829089A0) | 0xc | 1 / 755 | 134 |
| `SeatParameters` | 0xA2D3AE72 | 0x5b | 0x823A33A8 | 0x823F1988 | 0x83653E74 (0x823B5338) | 0x14 | 1 / 321 | 65 |
| `SeatToSeat` | 0x574C208A | 0x50 | 0x823A3548 | 0x823F1F48 | 0x83654004 (0x82908B48) | 0x8 | 1 / 77 | 8 |
| `SkirmishSpawnList` | 0xAFBA5846 | 0x15 | 0x823A2D80 | 0x823EE120 | 0x836538DC (0x823B3570) |  | none | 4 |
| `SkirmishZone` | 0xFC5923AF | 0x16 | 0x823A2D20 | 0x823EE080 | 0x83653890 (0x823B33B8) | 0x8 | 1 / 3 | 6 |
| `SocialUse` | 0x7E6BF93D | 0x53 | 0x823A2C60 | 0x823EDF10 | 0x836537F8 (0x823B3048) | 0x10 | 1 / 10 | 14 |
| `SoundAmbience` | 0x514CAD3A | 0x57 | 0x823A4238 | 0x823F3F40 | 0x83654C84 (0x823BA028) | 0x14 | 1 / 61 | 8 |
| `SoundEffect` | 0xB40954F5 | 0x54 | 0x823A41D8 | 0x823F3E38 | 0x83654C38 (0x823B9E38) | 0x1c | 11 / 1099 | 29 |
| `SoundInterior` | 0x05D1D9BA | 0x2 | 0x823A4298 | 0x823F4018 | 0x83654CD0 (0x823BA1E0) | 0xc | 1 / 1 | 5 |
| `SoundKey` | 0xAA54B95B | 0x5 | 0x823A3FE8 | 0x823F3B28 | 0x83654A5C (0x82909350) | 0x8 | 1 / 1753 | 5 |
| `SoundRuinKey` | 0xBC1F685D | 0x0 | 0x823A4050 | 0x823F3BD8 | 0x83654AD8 (0x823B9670) |  | none | 8 |
| `SpawnOnDeath` | 0x7D8A24A9 | 0x51 | 0x823A1D58 | 0x823F01F0 | 0x83652A40 (0x82907A40) | 0x10 | 4 / 193 | 10 |
| `SpeedLimit` | 0x9ADD960B | 0x4f | 0x823A5278 | 0x823F7580 | 0x83655B9C (0x823BF280) | 0xc | 1 / 3 | 7 |
| `SphereRegion` | 0x4CA3FD52 | 0x4f | 0x823A3900 | 0x823F23A8 | 0x8365437C (0x823B6D10) | 0x4 | 1 / 22 | 11 |
| `Squad` | 0x9788C501 | 0x1 | 0x823A18B8 | 0x823EF3E0 | 0x83652650 (0x823ACF30) | 0x4 | 3 / 14 | 9 |
| `SquadSource` | 0x0C641B52 | 0x8 | 0x823A1990 | 0x823EF468 | 0x83652718 (0x829077E0) | 0x4 | 4 / 26 | 5 |
| `SquadUnitLink` | 0x383DBB5F | 0x1 | 0x823A1918 | 0x823EF4F8 | 0x8365269C (0x82907778) | 0x8 | 4 / 57 | 10 |
| `StateMachine` | 0x98A3661F | 0x4f | 0x823A36B8 | 0x823F2220 | 0x83654184 (0x823B61E0) | 0x10 | 4 / 77 | 6 |
| `Sticky` | 0x97870D10 | 0x50 | 0x823A4B00 | 0x823F5AA0 | 0x83655448 (0x823BCBE0) | 0x4 | 1 / 3 | 9 |
| `Stimulus` | 0x06408D71 | 0x1 | 0x823A2AE0 | 0x823EDC38 | 0x836536C8 (0x823B2978) | 0xc | 3 / 115 | 13 |
| `StimulusModifier` | 0xB9388F0A | 0x1 | 0x823A2B40 | 0x823EDCE0 | 0x83653714 (0x823B2B20) | 0x18 | 1 / 6 | 6 |
| `Target` | 0xAFF6B246 | 0x1 | 0x823A2BA0 | 0x823EDDE8 | 0x83653760 (0x823B2CD8) | 0x4 | 3 / 19 | 5 |
| `TerrainFade` | 0x26AE8736 | 0x0 | 0x823A55F0 | 0x823F4B70 | 0x83655ED8 (0x823C0418) | 0x14 | 1 / 4 | 6 |
| `TerrainKey` | 0x0868B0CD | 0x2 | 0x823A4178 | 0x823F3DA8 | 0x83654BEC (0x823B9C80) | 0x4 | 1 / 265 | 4 |
| `TerrainObject` | 0x6C82EBE5 | 0x0 | 0x823A5590 | 0x823F4AE8 | 0x83655E8C (0x823C02C0) | 0x4 | 2 / 404 | 20 |
| `TickDamage` | 0x8DEF82AD | 0x29 | 0x823A4418 | 0x823F4300 | 0x83654E00 (0x823BA8C0) | 0x10 | 1 / 56 | 9 |
| `TimerResponse` | 0xC122D3ED | 0x50 | 0x823A1DC0 | 0x823F02C8 | 0x83652ABC (0x823AE658) | 0xc | 1 / 42 | 8 |
| `TinyGeometryObject` | 0x06468E56 | 0x50 | 0x823A10A0 | 0x823F48D8 | 0x83651F24 (0x823AAA60) | 0x4 | 1 / 7 | 6 |
| `TreeFoliage` | 0x2A8A1456 | 0x51 | 0x823A45A8 | 0x823F4550 | 0x83654F90 (0x82909758) | 0x20 | 1 / 16 | 5 |
| `TriggerOnTimer` | 0xFB35CD6F | 0x4f | 0x823A1CF8 | 0x823F0150 | 0x836529F4 (0x823AE200) | 0x8 | 1 / 44 | 9 |
| `Turret` | 0x01212327 | 0x52 | 0x823A1230 | 0x823EC738 | 0x83652054 (0x82907298) | 0x44 | 4 / 240 | 13 |
| `TurretCoupling` | 0xD28FEA46 | 0x51 | 0x823A27D8 | 0x823F14D8 | 0x83653438 (0x82908230) | 0xc | 1 / 62 | 6 |
| `VehicleAnimationSet` | 0x35E09A35 | 0x4f | 0x823A1F78 | 0x823ED208 | 0x83652C1C (0x823AEE28) | 0x8 | 1 / 158 | 12 |
| `VehicleDisguiseScale` | 0x8B3A2B88 | 0x2 | 0x823A2FB0 | 0x823EE5D0 | 0x83653AEC (0x823B3F50) | 0xc | 1 / 6 | 6 |
| `VehiclePart` | 0xC163F6F8 | 0x50 | 0x823A5400 | 0x823F7870 | 0x83655CFC (0x8290A1E0) | 0x10 | 1 / 608 | 8 |
| `WeaponBarrel` | 0x180E2B95 | 0x4f | 0x823A1618 | 0x823EECB0 | 0x8365243C (0x823AC4E0) | 0x4 | 1 / 181 | 6 |
| `WeaponCoupling` | 0x87F3C810 | 0x51 | 0x823A2770 | 0x823F1418 | 0x836533BC (0x829081C8) | 0xc | 1 / 150 | 11 |
| `WeaponEffects` | 0xF24D2021 | 0x4f | 0x823A1558 | 0x823EEB48 | 0x836523A4 (0x823A5CD0) | 0x10 | 1 / 168 | 5 |
| `WeaponHint` | 0xD390834A | 0x5b | 0x823A4730 | 0x823F4F10 | 0x836550F0 (0x823BB928) | 0x34 | 1 / 83 | 14 |
| `WeaponProjectileBase` | 0xEB505C8B | 0x5a | 0x823A1678 | 0x823EED38 | 0x83652488 (0x823AC698) | 0x28 | 1 / 181 | 29 |
| `WeaponRecoilVehicle` | 0x557E4B99 | 0x50 | 0x823A15B8 | 0x823EEC10 | 0x836523F0 (0x823AC320) | 0x8 | 1 / 24 | 5 |
| `WeaponScatter` | 0xE7234615 | 0x51 | 0x823A16D8 | 0x823EEF40 | 0x836524D4 (0x823A5BF0) | 0x1c | 1 / 42 | 6 |
| `WeaponScope` | 0x27CA777F | 0x4f | 0x823A1B18 | 0x823EF900 | 0x83652878 (0x823ADB30) | 0x14 | 1 / 2 | 5 |
| `WeaponThrown` | 0x24870CFF | 0x55 | 0x823A19F8 | 0x823EF598 | 0x83652794 (0x823AD610) | 0x34 | 1 / 6 | 19 |
| `WeaponTrigger` | 0xC526A637 | 0x4f | 0x823A1A58 | 0x823EF740 | 0x836527E0 (0x823AD7C0) | 0x8 | 1 / 2 | 7 |
| `WeaponUI` | 0xE5D5E31F | 0x50 | 0x823A1AB8 | 0x823EF7E8 | 0x8365282C (0x823AD978) | 0x18 | 1 / 81 | 6 |
| `Winch` | 0x9C6B3368 | 0x52 | 0x823A11C0 | 0x823EC538 | 0x83652008 (0x823AAF28) | 0x2c | 1 / 12 | 8 |

## Open

- What reads the `CHDR` words.
- How the layer reader stores `Name`.
- What each link component's extra word holds (Inferred: the linked object).
- The meaning of most individual fields; each component's own page (for
  example [hibernation.md](hibernation.md), [locomotion.md](locomotion.md),
  [damage.md](damage.md)) covers the ones mapped so far.
