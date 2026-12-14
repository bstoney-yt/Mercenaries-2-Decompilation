# Physics actors' parts, point chains and resource handlers

This page covers the uncited functions of 0x82160000-0x821AFFFF of the
Xbox 360 program: the rest of the physics glue after
[physics-glue-queries-and-event-queues.md](physics-glue-queries-and-event-queues.md),
the vehicle physics leftovers next to [vehicle-physics.md](vehicle-physics.md),
and a run of resource-type handlers at the end of the block.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `engphys-2026-12-03`); 17 functions already had names
from earlier work (vehicle teardowns, `CarSim_GroundProbe`,
`HeliSim_TiltAxes` and others) and keep them. Much of this block is VMX
vector code that does not decompile; those functions (`Vmx_*`, `*Vmx`)
are named by their callers only.

## Summary

- Traced: **a falling point.** `Ballistic_Step` 0x8218B8D0 adds
  -9.0 x dt to the vertical speed (world gravity 9.0, as in
  [physics-frame.md](physics-frame.md)) and moves the transform by
  speed x dt.
- Traced: **point chains.** `PointChain_Step` 0x82161D70 runs
  trunc(dt x 30 + 0.5) substeps, clamped to 1-5. Each substep adds a
  global force vector to all points but two (Inferred: the two ends),
  solves the links (`PointChain_SolveLinks` 0x82167E10, which uses a
  0.995 factor) and collisions (`PointChain_Collide` 0x82167F20), then
  sets a per-point vector to (0, -11.1, 0) (Open: its meaning). Afterwards the
  points are stored relative to the owner's position.
  `PointChain_SwayAll` 0x82161F78 advances a timer for every chain and
  sways it sideways with the sine table (x and z equal, y = 0). Open:
  which objects own chains (ropes, flags, cables).
- Traced: `Float_SafeAsin` 0x82163C68 returns the arcsine for inputs
  inside (-1, 1) and +/- pi/2 outside.
- Traced: **physics actor parts.** An actor holds its parts as one
  part (+0x4C) or an array (+0x54) with a count at +0x50. Twenty-odd
  helpers walk them (0x821825A8-0x82186C58): find a part by body or by
  key, add all parts to the world, union their bounds, test a spot is
  clear (used by `Rider_IsSpotClear` and `Debris_ScatterPieces`), set
  every part's collision filter (used by the laser designator).
- Traced: **contact filters and the collision effects queue.**
  `Contact_Accept` 0x821623F0 runs two filters; `CollisionFxQueue_Post`
  0x821639B8 adds a record to the collision effects queue (read by the
  existing `CollisionFxQueue_Read`).
- Traced: **Havok memory hooks.** Five functions (0x82163E30-0x82164058)
  report that the plain `hkMallocMemory` allocator does not implement
  an operation and either do nothing or forward to the OS.
  `HkScratch_Alloc` 0x821640D0 is a bump allocator.
- Traced: **resource handlers.** 0x821A9828-0x821AF5F0 hold load,
  unload and destructor functions for several resource types (vtables
  0x820C9680-0x820C99E8, base 0x820C96C8). Among them: the chatter
  table (`ChatterTable_Register` 0x821AD250 keeps a bounded list,
  `ChatterTable_Select` 0x821AC370 returns every entry that scores above
  zero), and an id table (`IdTable_Load` 0x821ADF08) searched by binary
  search (`IdTable_FindA`/`FindB`) from the network code.
- Traced: `Systems_InitGlobals` 0x821A8278 (from `Systems_Wire`) and
  `Systems_ResetForLevel` 0x821A8E28 (from `Level_LoadStep`) clear the
  engine's global tables; `Tables_InitDefaults` 0x821A9BF8 fills six
  256-slot tables and a set of name hashes.

## The rest (recovered code)

- Proximity pairs (0x82160018-0x82160D20): every frame, each listed
  point finds its nearest partner within its own radius; nodes come
  from a fixed pool.
- Joint store 0x83657920 helpers (0x82160DB8, 0x821619C0, 0x82161AA8).
- Ray-hit builders from Havok results (0x82165F68, 0x82166060), world
  locks (0x821670E0, 0x82164878), and a shape cache (0x82167970-0x82167D48).
- Nine static object tables (`ObjectTableC`-`K_Get`) used by
  `FastCollect_TableForKind` and the HUD entrance icons.
- Ragdoll build and bone mapping (0x8218F450-0x821929A0) and pose
  helpers (0x821931C8-0x82194000), mostly vector code.
- Winch rope helpers (0x82195728-0x82198D20), helicopter and tank
  simulation leftovers (0x8218C7A0, 0x82194CC0, 0x821A22A8-0x821A7028).

## The port today

| What | 360 | Rust |
|---|---|---|
| Falling point | v.y -= 9.0 dt; p += v dt | not checked |
| Point chains | 1-5 substeps at 30 per second; per-point (0, -11.1, 0) | not found in the port |
| Asin | clamped to +/- pi/2 | standard library |

## Port checklist

1. Find which objects own point chains (store 0x83657AE4) before
   porting; the step itself is traced above.

## Measurement

Coverage: 247 functions newly cited (230 newly named, tag
`engphys-2026-12-03`): 9,638 to 9,885 of 38,832 functions (24.82% to
25.46%). Every function of 0x82160000-0x821AFFFF is now cited.

## Still open

- The owners of point chains and the global force vector they use.
- The resource types handled by vtables 0x820C9680, 0x820C9758,
  0x820C97A0, 0x820C98C0, 0x820C9910, 0x820C9954 and 0x820C99E8.
- What the proximity pairs are for.

## Every function (address and name)

0x82160018 `ProxPairs_Update`, 0x82160708 `ProxPairs_Release`, 0x82160800 `ProxPairs_InitPool`, 0x82160908 `ProxTree_Propagate`, 0x82160A10 `ProxPairs_Rebuild`, 0x82160CB0 `ProxPairs_AllocNode`, 0x82160D20 `ProxPairs_Unlink`, 0x82160DB8 `Comp83657920_OnActorDestruct`, 0x82161278 `RefHolder_Release`, 0x82161370 `Phys_AxisDistance`, 0x821619C0 `Comp83657920_AllFlag`, 0x82161AA8 `Comp83657920_Count`, 0x82161B88 `PhysPart_ShapeExtent`, 0x82161D70 `PointChain_Step`, 0x82161F78 `PointChain_SwayAll`, 0x821620A8 `SineTable_Cos`, 0x82162208 `Contact_FilterA`, 0x821622E0 `Contact_FilterB`, 0x821623F0 `Contact_Accept`, 0x82162460 `PhysQuery_BuildFilter`, 0x821628D0 `ContactStore_Find`, 0x821629F8 `ContactStore_Key`, 0x82163258 `Phys_TuningScale`, 0x821636A0 `ContactRec_Init`, 0x821638A0 `Contact_Post`, 0x821639B8 `CollisionFxQueue_Post`, 0x82163AB8 `CollisionFxRec_Copy`, 0x82163C68 `Float_SafeAsin`, 0x82163D48 `HkStream_ReadN`, 0x82163DA0 `HkStream_WriteN`, 0x82163E30 `HkMalloc_NotImplA`, 0x82163EA8 `HkMalloc_ForwardA`, 0x82163F40 `HkMalloc_ForwardB`, 0x82163FE0 `HkMalloc_NotImplB`, 0x82164058 `HkMalloc_NotImplC`, 0x821640D0 `HkScratch_Alloc`, 0x82164120 `HkClasses_Register`, 0x82164260 `HkStream_Check`, 0x821642E8 `HkWorld_VisitA`, 0x821644D0 `HkWorld_VisitB`, 0x821646D8 `HkWorld_LockedQuery`, 0x82164878 `HkWorld_Unlock`, 0x82164908 `PhysWorld_AddActiveA`, 0x821649B0 `PhysWorld_AddActiveB`, 0x82165880 `HkObject_DeletingDtor`, 0x821658E0 `PhysSceneObj_Dtor`, 0x82165C10 `Vmx_Phys_A`, 0x82165DE8 `Vmx_Phys_B`, 0x82165F68 `RayHit_FromHkRay`, 0x82166060 `RayHit_FromHkShape`, 0x82166168 `HkWorld_CastRayVmx`, 0x821662C8 `HkWorld_CastBatch`, 0x82166760 `PhysWorld_ProbeShape`, 0x82166B08 `Vmx_Phys_C`, 0x82166BE8 `HkWorld_Linear`, 0x82166E90 `PhysShape_ClosestQuery`, 0x821670E0 `HkWorld_Lock`, 0x82167200 `Vmx_Phys_D`, 0x82167470 `HkArray_FreeE`, 0x82167860 `HkShape_Size`, 0x821678E8 `HkShape_Clone`, 0x82167970 `ShapeCache_Add`, 0x82167CF0 `ShapeCache_Release`, 0x82167D48 `ShapeCache_Free`, 0x82167E10 `PointChain_SolveLinks`, 0x82167F20 `PointChain_Collide`, 0x821755C0 `Word_Get8`, 0x8217B8B8 `Humans_SnapshotList`, 0x8217DC40 `Vec3_SmoothPerSixtieth`, 0x82180610 `PhysAction_DeletingDtor`, 0x821806E8 `PhysAction_DetachWorld`, 0x82180C38 `PhysActor_ConstraintsOffA`, 0x82180D80 `PhysActor_ConstraintsOffB`, 0x821825A8 `PhysActor_ReleaseParts`, 0x82182608 `PhysActor_PartIndexOf`, 0x82182688 `PhysActor_FindPartA`, 0x82182788 `PhysActor_FindPartB`, 0x82182A30 `PhysActor_AddPartsToWorld`, 0x82182C48 `PhysActor_AnyPartFlag`, 0x82182D58 `PhysActor_PartsBounds`, 0x82183048 `PhysActor_FirstPartBody`, 0x821830C8 `PhysActor_StepParts`, 0x82183B38 `PhysActor_SyncComp836570F4`, 0x82184680 `Comp836571D4_Get`, 0x821847E8 `PhysActor_PartsCheck`, 0x82184858 `PhysActor_SetPartsVmx`, 0x82184988 `PhysActor_ResetVmx`, 0x82184C10 `PhysActor_TestPartsClear`, 0x82184D60 `FakeWheel_Init`, 0x82184EE8 `PhysActor_TeleportVmx`, 0x82185200 `PhysActor_PartAt`, 0x82185770 `PhysActor_PartIndexByKey`, 0x821857E0 `PhysActor_ForEachPartCall`, 0x82185BD0 `PhysActor_VmxC`, 0x82185F80 `PhysTemplate_Get`, 0x82186058 `PhysActor_Mass`, 0x82186248 `PhysActor_ApplyTemplateHash`, 0x82186360 `PhysActor_PartsMeasure`, 0x82186678 `PhysActor_SetPartsFilter`, 0x82186C58 `PhysActor_SyncComp83651A1C`, 0x82186F08 `PhysActivator_Deactivate`, 0x82187298 `ResRef_Resolve`, 0x82187348 `PtrList_ClearC`, 0x82187458 `PhysActivator_Insert`, 0x821874C0 `PhysActivator_Erase`, 0x82187528 `PhysBodyCallbackA`, 0x821875B0 `PhysBodyCallbackB`, 0x82187638 `PhysBodyCallbackC`, 0x821876C0 `PhysCallbackObjA_DeletingDtor`, 0x82187708 `PhysCallbackObjB_DeletingDtor`, 0x821877B8 `GrappleList_Push`, 0x821878B0 `GrappleList_Remove`, 0x82187A30 `Quat_NormaliseSafe`, 0x82187AC0 `Xform_VmxB`, 0x82187B78 `Aabb_ContainsPoint`, 0x82187D10 `Vec3_NotEqual`, 0x82187DB8 `ResMgr_Instance`, 0x82187ED0 `ObjectTableC_Get`, 0x82188560 `BoatPhys_VtC8`, 0x821885D8 `PhysVehicle_ResetInputs`, 0x82188660 `PhysVehicle_SpeedCheck`, 0x82188A80 `ObjectTableD_Get`, 0x82188CB8 `CarPhys_Destruct`, 0x82188DC8 `CarPhys_UpdateBounds`, 0x8218B3A0 `PhysDamage_PostEvent`, 0x8218B650 `ObjectTableE_Get`, 0x8218B8D0 `Ballistic_Step`, 0x8218BAF0 `ObjectTableF_Get`, 0x8218BBC8 `HeliPhys_Destruct`, 0x8218C7A0 `HeliPhys_GroundQuery`, 0x8218C998 `ObjectTableG_Get`, 0x8218DCB8 `ObjectTableH_Get`, 0x8218DDA8 `ObjectTableI_Get`, 0x8218E068 `OccluderPhys_Destruct`, 0x8218E800 `Effects_PhysStep`, 0x8218F048 `HkTable_Select`, 0x8218F218 `PhysActionA_DeletingDtor`, 0x8218F280 `Anim_Duration`, 0x8218F290 `ResMgr_FindAnim`, 0x8218F450 `RagdollPhys_LogBones`, 0x8218F528 `RagdollPhys_Destruct`, 0x8218F790 `RagdollPhys_FindBone`, 0x8218F838 `RagdollPhys_MapBones`, 0x82190348 `HkArray_FreeA`, 0x821903F8 `PhysShared_Release`, 0x82190700 `RagdollPose_Copy`, 0x82190880 `Vmx_Ragdoll_A`, 0x82190E58 `HkArray_FreeB`, 0x821916C0 `RagdollPose_Vmx`, 0x82191F00 `RagdollPose_Blend`, 0x821921A0 `Vmx_Ragdoll_B`, 0x82192918 `HkObject_Delete`, 0x821929A0 `RagdollPhys_Build`, 0x82192FB0 `HkArray_InitA`, 0x82193048 `HkArray_PopA`, 0x821930C0 `HkArray_InitB`, 0x82193148 `HkArray_PopB`, 0x821931B8 `Word_SetAt4`, 0x821931C8 `Pose_BoneLocal`, 0x82193608 `Pose_CopyHk`, 0x821939A0 `Pose_TrackPtr`, 0x821939B8 `Pose_Sample`, 0x82193D40 `Vmx_Pose_A`, 0x82193D68 `Xform_FromQuatPos`, 0x82193DF0 `Vmx_Pose_B`, 0x82193E30 `HkArray_FreeC`, 0x82193F48 `Pose_ToWorldVmx`, 0x82194000 `Pose_BoneAt`, 0x82194038 `HkArray_FreeD`, 0x821940E8 `Anim_IsKind2or4`, 0x82194110 `ObjectTableJ_Get`, 0x821941E8 `TankPhys_Destruct`, 0x82194788 `ObjectTableK_Get`, 0x82194A28 `TerrainPhys_Destruct`, 0x82194B38 `TerrainPhys_Query`, 0x82194CC0 `HeliPhys_ProbeDown`, 0x82195578 `WinchPhys_Destruct`, 0x82195728 `Winch_TargetBody`, 0x82197208 `Winch_ReleaseAll`, 0x82197620 `Winch_PlayerHook`, 0x82198638 `Winch_AttachEffect`, 0x82198770 `Winch_UpdateRope`, 0x82198988 `Winch_BuildRope`, 0x82198D20 `Winch_PostEvent`, 0x8219E1A0 `CarSim_GroundProbe`, 0x8219E528 `CarSim_WheelContact`, 0x821A1400 `HeliSim_SetParams`, 0x821A14E0 `HeliAction_DeletingDtor`, 0x821A1D30 `ShortSlots_CountUsed`, 0x821A22A8 `HeliSim_Forces`, 0x821A37F8 `HeliSim_RotorVmx`, 0x821A3998 `HeliSim_TiltAxes`, 0x821A3EB0 `HeliAction2_DeletingDtor`, 0x821A40E8 `TankSim_Vmx`, 0x821A4710 `TankAction_Destruct`, 0x821A4E18 `TankAction_Vt24`, 0x821A5828 `TankSim_ApproachValue`, 0x821A6778 `PhysConstraint_Init`, 0x821A7028 `TankSim_TrackVmx`, 0x821A8278 `Systems_InitGlobals`, 0x821A8E28 `Systems_ResetForLevel`, 0x821A9828 `ResHandler9680_DeletingDtor`, 0x821A9878 `ResHandler9680_Dtor`, 0x821A98E0 `ResHandler9680_Load`, 0x821A9A88 `ResHandler9680_Unload`, 0x821A9B10 `ResHandler_InitFlags`, 0x821A9BF8 `Tables_InitDefaults`, 0x821AC300 `ChatterTable_DeletingDtor`, 0x821AC370 `ChatterTable_Select`, 0x821AC6F8 `ChatterEntry_Score`, 0x821AD250 `ChatterTable_Register`, 0x821AD2D0 `ChatterTable_Unregister`, 0x821AD3A8 `HashMap100_Find`, 0x821AD410 `HashMap100_Insert`, 0x821AD470 `HashMap200_Find`, 0x821AD580 `ResHandler9758_DeletingDtor`, 0x821AD5D0 `ResHandler9758_Dtor`, 0x821AD640 `ResHandler9758_Load`, 0x821AD6C8 `ResHandler9758_Unload`, 0x821AD750 `ResHandler97A0_DeletingDtor`, 0x821ADBB0 `ResHandlerBase_DeletingDtorA`, 0x821ADBF8 `ResHandler_SetCurrent`, 0x821ADCB8 `ResList_RegisterAll`, 0x821ADD20 `ResList_UnregisterAll`, 0x821ADE20 `IdTable_DeletingDtor`, 0x821ADE70 `IdTable_Dtor`, 0x821ADF08 `IdTable_Load`, 0x821AE1E8 `IdTable_FindA`, 0x821AE268 `IdTable_FindB`, 0x821AE2E8 `ResHandlerBase_DeletingDtorB`, 0x821AE330 `HkResHandler_Load`, 0x821AE430 `HkResObject_DeletingDtor`, 0x821AE4C8 `ResHandler98C0_DeletingDtor`, 0x821AE540 `ResHandler98C0_Release`, 0x821AE758 `ResHandler9954_DeletingDtorA`, 0x821AE7A0 `Comp836546A0_Apply`, 0x821AE820 `Comp836546A0_Set`, 0x821AE8A8 `Comp836546A0_Get`, 0x821AE950 `ResHandler9954_DeletingDtorB`, 0x821AE998 `ResHandler9910_DeletingDtor`, 0x821AE9E8 `ResHandler9910_Dtor`, 0x821AEA40 `ResHandler9910_Load`, 0x821AEC00 `ResHandler9910_Unload`, 0x821AF040 `Tracked_NearestDistance`, 0x821AF2A8 `ResHandlerBase_DeletingDtorC`, 0x821AF588 `ResHandler99E8_DeletingDtor`, 0x821AF5F0 `ResHandler99E8_Clear`.
