# Physics glue: deferred queries, event queues and helpers

This page covers the uncited functions of 0x82150000-0x8215FFFF of the
Xbox 360 program, the start of the physics glue that sits between the
game and Havok. The physics step itself (0x82152E20) and most of the
block were already cited through [physics-frame.md](physics-frame.md),
[physics-glue.md](physics-glue.md) and the vehicle pages; what was left
is:

- the **deferred physics query** system: rays and shape casts that
  game code submits in one frame and reads back in the next;
- `PgHavokManager`'s construction, start-up and tear-down;
- the reader functions of nine engine event queues and of a six-queue
  subscription manager the physics step drains;
- small vector, box, list and pool helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `physglue-2026-12-03`).

## Summary

- Traced: **queries are answered one frame late.** Game code does not
  cast rays directly. `PhysQuery_SubmitRay` 0x8215A1C0 (and
  `PhysQuery_SubmitShape` 0x8215A9D8, `PhysQuery_SubmitLine`
  0x8215AC90) copies the request into this frame's batch and returns a
  handle: the batch generation (a 16-bit counter) in the high half and
  the slot number plus one in the low half. A handle of 0 means the
  request was refused.
- Traced: **per-frame limits.** A frame holds at most 512 ray requests
  (0x80 bytes each) and 128 shape requests; `PhysQuery_AllocSlot`
  0x8215A828 returns -1 past those limits and clamps the counter.
- Traced: **the batch runs inside the game frame.**
  `PhysQuery_FrameStep` 0x82159220 (called from `Game_FrameUpdate`)
  marks the system busy, takes a 256 KB scratch block, and runs every
  queued group (`PhysQuery_RunSlot` 0x8215B378 for the two halves,
  `PhysQuery_RunBatch` 0x8215B5D8 for each group).
  `PhysQuery_FrameEnd` 0x82159DB8 then swaps the request and result
  buffers, resets the counters, adds one to the generation and clears
  the busy flag.
- Traced: **reading a result.** `PhysQuery_GetResult` 0x8215AB88 and
  `PhysQuery_IsDone` 0x8215AD80 accept a handle only when its
  generation plus one equals the current generation, so results can be
  read during exactly the frame after the one that submitted them.
  Result records are 0xD0 bytes. `PhysQuery_IsStale` 0x8215AF00 answers
  true while the system is busy or for any other generation.
- Traced: **event queues.** Each engine event queue keeps a bit per
  reader (8 or 16 readers). `AddReader` takes the lowest free bit;
  `RemoveReader` clears it and compacts; `Read` copies the events that
  reader has not seen and clears its bit; `Compact` drops events that
  no reader still owes. This block holds those functions for queues
  0x8319C8B8 (animation), 0x831A6CF0, 0x831C2498 (16 readers;
  population, stimulus and vehicle lights), 0x83226AE8 (8 readers;
  melee and weapons), 0x8322D788, 0x8322DC38, 0x8322E4F0, 0x8322E648
  and 0x83238F90. `PgHavokManager_Init` 0x821541E0 takes reader bits on several of them.
- Traced: **six-queue manager.** `SixQueue_Init` 0x8215E740 and
  `SixQueue_Shutdown` 0x8215E968 own four reader queues (A-D) that the
  physics step drains each substep (`SixQueue_DrainA`-`D`,
  0x8215EA30-0x8215EE58, called from 0x82152E20). Six setters
  (0x8215F9C8-0x8215FE40) clamp an index argument to 0-2 before
  copying a record. Open: what the queues carry; vehicle lights read queue C.
- Traced: **node pool.** `NodePool_Init` 0x82157708 makes, once, a
  32 KB pool of 4,096 eight-byte list nodes chained into a free list;
  `PtrList_PushPooled` 0x82157460 takes nodes from it.
- Traced: **sine-table rotation.** `Quat_FromAxisAngle` 0x8215BE60 looks
  up the engine's 8192-entry sine table (0x82B56558, already used by
  `script_math.rs`): the axis is scaled by the sine entry and the w term
  is the entry a quarter-turn (0x800) earlier, negated. Inferred: it is
  a half-angle quaternion; the scale constants were not read.
- Traced: `Vec3_FlatNormalise` 0x8215E2F8 drops the height (y = 0) and
  normalises x and z, giving zero when the vector is vertical.

## The rest (recovered code)

- Vector helpers (copy, subtract, dot, length, scale, negate, set,
  abs, min, max, clamp, sign) and box helpers (`Aabb_Contains`,
  `Aabb_Union`, `Aabb_GrowMax`). Eight small functions are vector-unit
  (VMX128) code that the decompiler cannot read (`Vec4_VmxOpA`-`G`,
  `Xform_VmxOp`); their callers are animation and Havok code.
- `PgHavokManager`: constructor 0x821521F0 (from `Systems_Wire`),
  destructors 0x82152368/0x821525B8, world set-up 0x821581B8, the
  level-load step 0x82154BA0, and the instance getter 0x82151A70
  (global 0x831334C8; the Havok world is at +0x224).
- A physics listener class (vtable 0x820C7958) kept in a list at
  0x82EC4E10 with its count at 0x8313349C.
- A pair store over component store 0x83656084 (0x82150898-0x82150C90).
- Ray-hit record helpers used by `Projectile_HitTest` (0x82157A58,
  0x82157B00) and two helpers of `Impact_ScatterDebris` (0x82157BF8,
  0x82157F70; see [debris.md](debris.md)).
- Part keys (0x8215E398-0x8215E5E8) that name a body part by shape.
- Attachments (vtable 0x820C7A24, 0x8215C228-0x8215C840) and tethers
  (0x8215D158-0x8215D6B8): Open, named by shape of the code only.

## The port today

| What | 360 | Rust |
|---|---|---|
| Ray and shape casts | queued; result readable the next frame only | cast immediately (not checked against this) |
| Query limits | 512 rays, 128 shape casts per frame | none |
| Flat direction | y = 0, normalise x/z, zero when vertical | not checked |

## Port checklist

1. Decide whether AI and projectile casts in the port should keep the
   360's one-frame delay (`PhysQuery_SubmitRay` then
   `PhysQuery_GetResult` the next frame). Sight checks and aim picks
   (`PlayerSlot_PickAimTarget`, `Mind_FadePercepts`) use it.
2. Cap queued casts at 512 rays and 128 shape casts per frame, refusing
   the rest with a 0 handle.

## Measurement

Coverage: 196 functions newly cited (all named, tag
`physglue-2026-12-03`): 9,410 to 9,606 of 38,832 functions (24.23% to
24.74%). Every function of 0x82150000-0x8215FFFF is now cited.

For the port: submit 600 rays in one frame and check that 512 get
handles and the rest get 0; read a handle in the same frame (refused),
the next frame (accepted) and two frames later (refused).

## Still open

- What queues 0x831A6CF0, 0x8322D788, 0x8322DC38, 0x8322E4F0,
  0x83238F90 and the six-queue manager's queues carry.
- `PhysShape_Kind7Scalar`/`Vector` (0x82150078, 0x821501C0): a query on
  shape kind 7, mostly vector code.
- The attachment and tether classes.

## Every function (address and name)

0x82150078 `PhysShape_Kind7Scalar`, 0x821501C0 `PhysShape_Kind7Vector`, 0x821504A8 `Vec3_CopyA`, 0x821504C8 `Vec4_VmxOpA`, 0x82150500 `Vec4_VmxOpB`, 0x82150520 `Vec3_Sub`, 0x82150558 `Vec3_Dot`, 0x821505F0 `Vec3_Length`, 0x82150610 `Vec3_Scale`, 0x82150638 `Float_Abs`, 0x82150640 `Vec3_Set`, 0x82150650 `Vec3_CopyB`, 0x82150670 `Xform_CopyA`, 0x82150790 `Vec3_Negate`, 0x821507B8 `Ptr_Offset30`, 0x821507C0 `Array_ConstructEach`, 0x82150800 `Xform_CopyB`, 0x82150888 `HandleTable_Slot`, 0x82150898 `PairStore_Add`, 0x82150938 `PairStore_Find`, 0x821509D8 `CompStore83656084_SyncPhysics`, 0x82150AD0 `PairStore_BindBody`, 0x82150C90 `PhysPair_Update`, 0x82150FD0 `Quat_Normalise`, 0x82151098 `Xform_VmxOp`, 0x82151150 `RefCount_Release`, 0x82151190 `Handle_HighBitClear`, 0x821511A8 `PhysListener_Register`, 0x821512A8 `PhysListener_Unregister`, 0x82151338 `PhysListener_Create`, 0x82151408 `PhysListener_Dtor`, 0x821514D8 `PhysListener_SetDirection`, 0x82151558 `PhysListener_Refresh`, 0x82151718 `PhysListener_Detach`, 0x821517D0 `PhysHandle_Dtor`, 0x82151838 `PhysPool_Grow`, 0x82151918 `PhysCallback_Dispatch`, 0x82151980 `PhysCallback_Reset`, 0x82151A08 `Thread_Heap`, 0x82151A18 `Vec4_VmxOpC`, 0x82151A28 `PhysObjectA_Dtor`, 0x82151A70 `PgHavokManager_Instance`, 0x82151A80 `PoolAllocA_Dtor`, 0x82151B10 `PoolAllocB_Dtor`, 0x82151BB0 `PoolAllocB_Release`, 0x82151C20 `PhysObjectB_Dtor`, 0x82151C68 `PhysTable_Visit`, 0x82151D90 `PhysContact_OnRemove`, 0x82151E30 `PhysObjectC_Dtor`, 0x82151E78 `ContactRec_Clear`, 0x82151EC0 `PhysObjectD_Dtor`, 0x82151F88 `ObjectTableA_Get`, 0x82152070 `ObjectTableB_Get`, 0x82152118 `PhysShapeA_Dtor`, 0x82152160 `PhysShapeB_Dtor`, 0x821521A8 `PhysShapeC_Dtor`, 0x821521F0 `PgHavokManager_Ctor`, 0x82152368 `PgHavokManager_DeletingDtor`, 0x821525B8 `PgHavokManager_Dtor`, 0x82152728 `PhysBody_HasConstraint2001`, 0x82152A40 `PgHavokManager_StepIdle`, 0x82152DC8 `PgHavokManager_Lock`, 0x82153468 `ObjectTable_Flush`, 0x82153540 `PgHavokManager_QueryAabb`, 0x82153988 `PgHavokManager_RayCast`, 0x82154020 `PhysWorld_ProbeA`, 0x821540C8 `PhysWorld_ProbeB`, 0x821541E0 `PgHavokManager_Init`, 0x82154BA0 `PhysLevel_LoadStep`, 0x82155110 `PhysEvent_Post`, 0x821551D8 `Vec4_VmxOpD`, 0x821555C0 `PhysBody_HasProperty2008`, 0x82155778 `Queue8319C8B8_Read`, 0x82155930 `Queue8319C8B8_RemoveReader`, 0x82155A10 `Queue831A6CF0_Read`, 0x82155B88 `Queue831C2498_Read`, 0x82155D38 `Queue831C2498_AddReader`, 0x82155D90 `Queue831C2498_RemoveReader`, 0x82155E70 `Queue83226AE8_Read`, 0x82155FF0 `Queue83226AE8_AddReader`, 0x82156048 `Queue83226AE8_RemoveReader`, 0x82156128 `Queue8322D788_Read`, 0x821562A0 `Queue8322DC38_Read`, 0x82156408 `Queue8322E4F0_Read`, 0x82156560 `Queue8322E648_Read`, 0x821566C0 `Queue8322E648_RemoveReader`, 0x82156800 `Queue83238F90_Read`, 0x821569E8 `ContactRec_Copy`, 0x82156AC8 `Queue8319C8B8_Compact`, 0x82156B90 `Queue831A6CF0_Compact`, 0x82156C30 `Queue831C2498_Compact`, 0x82156CF8 `Queue83226AE8_Compact`, 0x82156D88 `Queue8322D788_Compact`, 0x82156E20 `Queue8322DC38_Compact`, 0x82156EB0 `Queue8322E4F0_Compact`, 0x82156F30 `Queue8322E648_Compact`, 0x82156FB0 `Queue83238F90_Compact`, 0x82157050 `PtrList_Push`, 0x82157148 `SmallArray_Grow`, 0x82157230 `Arg_Second`, 0x821572C0 `Vec4_VmxOpE`, 0x821572D0 `Vec4_VmxOpF`, 0x821572E8 `Float_Min`, 0x821572F8 `Float_Max`, 0x82157308 `PhysRayRec_Init`, 0x82157380 `PhysShape_ClosestVmx`, 0x82157430 `Vec4_VmxOpG`, 0x82157460 `PtrList_PushPooled`, 0x82157530 `PhysSceneObj_DeletingDtor`, 0x82157580 `PtrList_ClearA`, 0x82157620 `PtrList_ClearB`, 0x821576C0 `Array_DestroyEach`, 0x82157708 `NodePool_Init`, 0x82157798 `Allocator_SetVtable`, 0x821577A8 `AllocatorA_Dtor`, 0x82157808 `AllocatorB_Dtor`, 0x82157850 `PhysObjectE_Dtor`, 0x82157958 `PhysBody_FindProperty`, 0x821579B0 `Byte_Set`, 0x82157A58 `RayHit_Copy`, 0x82157B00 `RayHit_FromQuery`, 0x82157BE0 `RayHit_ClearFlags`, 0x82157BF8 `Debris_ScatterPieces`, 0x82157F70 `Debris_ScatterOne`, 0x821581B8 `PgHavokManager_InitWorld`, 0x82159188 `PhysQuery_ResetRay`, 0x82159220 `PhysQuery_FrameStep`, 0x82159DB8 `PhysQuery_FrameEnd`, 0x82159FB8 `PhysQuery_RunRay`, 0x8215A1C0 `PhysQuery_SubmitRay`, 0x8215A268 `PhysQuery_CopyRequest`, 0x8215A3D0 `PhysQuery_CopyRayResult`, 0x8215A498 `PhysQuery_RunShape`, 0x8215A828 `PhysQuery_AllocSlot`, 0x8215A9D8 `PhysQuery_SubmitShape`, 0x8215AA60 `PhysQuery_CopyShapeResult`, 0x8215AB88 `PhysQuery_GetResult`, 0x8215AC10 `PhysQuery_SlotAt`, 0x8215AC90 `PhysQuery_SubmitLine`, 0x8215AD80 `PhysQuery_IsDone`, 0x8215ADF8 `PhysQuery_TakeRayResult`, 0x8215AE88 `PhysQuery_TakeShapeResult`, 0x8215AF00 `PhysQuery_IsStale`, 0x8215AF58 `PhysQuery_BuildSweep`, 0x8215B078 `PhysQuery_RunSweep`, 0x8215B378 `PhysQuery_RunSlot`, 0x8215B5D8 `PhysQuery_RunBatch`, 0x8215BBD0 `Int_Min`, 0x8215BBE0 `Aabb_GrowMax`, 0x8215BC60 `Vec_SetY`, 0x8215BC68 `Aabb_MergeIfOutside`, 0x8215BCC8 `Aabb_Contains`, 0x8215BD60 `Aabb_Union`, 0x8215BDE0 `PhysQuery_ResetShape`, 0x8215BE60 `Quat_FromAxisAngle`, 0x8215BEE8 `Word_Set`, 0x8215C228 `PhysAttach_DeletingDtor`, 0x8215C6D8 `PhysAttach_Detach`, 0x8215C758 `PhysAttach_Update`, 0x8215C840 `PhysAttach_UpdateAll`, 0x8215D158 `PhysTether_Create`, 0x8215D238 `PhysTether_Step`, 0x8215D6B8 `PhysTether_Gather`, 0x8215DE68 `PhysBodyRef_DeletingDtor`, 0x8215DEB8 `PhysBodyRef_Dtor`, 0x8215DF28 `PhysBodyRef_Update`, 0x8215E2F8 `Vec3_FlatNormalise`, 0x8215E368 `Float_Clamp`, 0x8215E380 `Float_Sign`, 0x8215E398 `PartKey_Resolve`, 0x8215E490 `PartKey_Make`, 0x8215E560 `PartKey_FromShape`, 0x8215E5E8 `PartKey_FromBody`, 0x8215E740 `SixQueue_Init`, 0x8215E968 `SixQueue_Shutdown`, 0x8215EA30 `SixQueue_DrainA`, 0x8215EB90 `SixQueue_DrainB`, 0x8215ECF0 `SixQueue_DrainC`, 0x8215EE58 `SixQueue_DrainD`, 0x8215EFB8 `SixQueueA_Read`, 0x8215F120 `SixQueueA_RemoveReader`, 0x8215F1F8 `SixQueueB_Read`, 0x8215F360 `SixQueueB_RemoveReader`, 0x8215F438 `SixQueueC_Read`, 0x8215F5A8 `SixQueueC_RemoveReader`, 0x8215F680 `SixQueueD_Read`, 0x8215F7F0 `SixQueueD_RemoveReader`, 0x8215F8C8 `SixQueue_CompactSmall`, 0x8215F948 `SixQueue_CompactLarge`, 0x8215F9C8 `SixQueue_SetLevelA`, 0x8215FAA8 `SixQueue_SetLevelB`, 0x8215FBA0 `SixQueue_SetLevelC`, 0x8215FC80 `SixQueue_SetLevelD`, 0x8215FD60 `SixQueue_SetLevelE`, 0x8215FE40 `SixQueue_SetLevelF`, 0x8215FF20 `PhysGlobals_Reset`.
