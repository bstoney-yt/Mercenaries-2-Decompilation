# Resource manager internals, the math library, streams and ini files

Mapped 2026-12-05. The resource manager's levels, queues and read order
are in [streaming.md](streaming.md); this page names the rest of its code
(0x82845390-0x8284A388): the 256-slot type map, the block allocator, the
archive and its 64-slot handle table, listener lists and the read request
steps. It also names the engine's math library (0x82853640-0x82856FFF:
quaternions, transforms, vectors, angles), its byte and file streams and
the ini reader the boot files use (0x82856FD0-0x82857FFF).

Provenance: **from the 360 code**. Each name was given in the main Ghidra
project (tag `map5`, 2026-12-05) after reading the function's callers,
callees, strings and constants. Names describe what the code does; where
a role is a best reading rather than certain, the note says so. Nothing
here is decompiler output.

**What the port needs from here**

- Mostly nothing to translate: the port has its own asset loader and uses
  `glam` for math. The math names make every caller elsewhere readable.
- Two numeric details worth matching when a ported system depends on
  them: angle differences wrap (0x828540C0) and normalizing a zero vector
  is safe (0x82855440).
- The ini reader (0x82857DB0, 0x82857F78 and the readers around it) is
  what `first.ini` and the boot settings go through
  ([game-flow.md](game-flow.md)).
- The network bitstream and session code from 0x8284A5C8 to 0x82853638 is
  co-op and online, left unmapped on purpose.

## Resource manager internals (0x82845390-0x8284A387)

| Address | Name | What it does |
|---|---|---|
| 0x82845390 | `ResMgr_Lock` | resource manager lock |
| 0x828453A0 | `ResMgr_Unlock` | resource manager unlock |
| 0x828453B0 | `Res_ReleaseAndRaiseLevel` | res vtable +0x2C then level+1 |
| 0x82845408 | `ResMgr_UnloadSteps` | unload a resource: level change, release, drop refs |
| 0x82845498 | `ResMgr_HashFindSlot` | 256-slot hash map find (returns slot or default) |
| 0x82845500 | `ResMgr_HashSet` | 256-slot hash map insert, bumps count |
| 0x828456A0 | `ResBlockAlloc_Init` | block allocator init, 16-byte blocks |
| 0x82845710 | `ResBlockAlloc_PopFree` | take a free block from the ring |
| 0x828457B0 | `ResBlockAlloc_PopUsed` | take next used block |
| 0x82845850 | `ResMgr_HashClear` | clear 256-slot hash map |
| 0x82845B28 | `ResMgr_LockedVcall30` | lock, call res vtable +0x30, unlock |
| 0x82845C28 | `ResMgr_DispatchByHash` | find handler by type hash, call it |
| 0x82845CA0 | `ResMgr_UnloadLocked` | lock + unload steps |
| 0x82845D08 | `ResBlockAlloc_PopFreeGlobal` | global allocator (0x82E7DDE4) pop free |
| 0x82845D28 | `ResBlockAlloc_PopUsedGlobal` | global allocator pop used |
| 0x82845D48 | `ResBlockAlloc_InFlight` | blocks in flight (head-tail) |
| 0x82845D70 | `ResMgr_ReleaseOne` | release one resource and drop its level |
| 0x82845E98 | `ResMgr_AddPending` | add resource to pending list |
| 0x82845F28 | `ResMgr_FindByTypeId` | hash find by (type<<16/id)+1 |
| 0x82845F98 | `ResMgr_ClearLoadFlags` | clear load flag byte +0x36 on all packages |
| 0x82845FC8 | `ResMgr_PackagesSetState` | apply state to every package |
| 0x828461C8 | `ResMgr_ReloadChanged` | reload packages that report changed |
| 0x82846220 | `ResMgr_Init` | build resource manager singleton |
| 0x82846408 | `ResBlockAlloc_Ensure` | grow global block allocator |
| 0x82846590 | `ResMgr_ReleaseLocked` | lock + release resource |
| 0x82846B48 | `ResMgr_SortFinished` | insert finished read into list by sequence |
| 0x828479F0 | `Res_RefTotal` | total refs (sum of three u16 counters) |
| 0x82847A10 | `Res_VcallUnload` | res vtable +0x40 |
| 0x82847A20 | `Res_MarkUnloading` | set flag 4 at +0x16, vtable call once |
| 0x82847A50 | `Res_SetLevel` | change resource level (bits 7-9 of +0x16) |
| 0x82847F48 | `Archive_Reset` | zero archive tables |
| 0x82848010 | `Archive_IsOpen` | byte +0x455 |
| 0x82848098 | `Archive_Ctor` | archive ctor, vtable 0x82077048 |
| 0x82848138 | `GameFlowTables_DtorBase` | reset vtable 0x82077000 |
| 0x82848148 | `Archive_EntryLookup` | lookup current-language entry |
| 0x828481D0 | `Archive_FindByHash` | find entry by name hash |
| 0x828482E8 | `Archive_Close` | release handle slot, free tables |
| 0x82848390 | `Archive_EntryCount` | count used of 4 slots |
| 0x828483D8 | `Archive_EntryGetA` | entry slot getter |
| 0x82848468 | `Archive_EntryGetB` | entry slot getter (locked) |
| 0x828484F0 | `Archive_EntryGetC` | entry slot getter |
| 0x82848570 | `Archive_EntryFindA` | find in entry slots |
| 0x82848618 | `Archive_EntryFindB` | find in entry slots |
| 0x828487E8 | `Archive_EntryResolve` | resolve entry to resource via type id |
| 0x82848870 | `Archive_EntryGetD` | entry slot getter |
| 0x82848920 | `Archive_AllocTables` | alloc tables on open |
| 0x82848DF8 | `HandleTable64_Init` | 64-slot handle table init |
| 0x82848E20 | `HandleTable64_Add` | add to first empty slot |
| 0x82848E78 | `HandleTable64_Remove` | remove by index |
| 0x82848FC0 | `ResList_WalkA` | walk registered lists (reverse) |
| 0x82849058 | `ResList_WalkB` | walk registered lists |
| 0x82849200 | `ResList_WalkC` | walk registered lists |
| 0x828492F8 | `ResList_NotifyRead` | notify listeners of read state |
| 0x82849380 | `ResList_NotifyLoaded` | notify listeners of load |
| 0x82849408 | `ResList_NotifyUnloaded` | notify listeners of unload |
| 0x82849490 | `ResList_NotifyChanged` | notify listeners of change |
| 0x82849560 | `ReadReq_IsActive` | state byte +0x34 > 0 |
| 0x82849580 | `ReadReq_CanRetry` | retry test on state +0x34 |
| 0x828495E0 | `ReadReq_State` | read state 0-3 |
| 0x82849620 | `ReadReq_FreeBuffers` | free buffers +0x60/+0x38 |
| 0x82849680 | `ReadReq_Commit` | commit a finished read |
| 0x82849818 | `ReadReq_NotifyChanged` | notify listeners for this request |
| 0x82849830 | `ReadReq_StampSequence` | sequence number from 0x82B56550 |
| 0x828498F8 | `ReadReq_TryStart` | start read if idle |
| 0x82849A68 | `ReadReq_IoState` | io state from handle +0x1C |
| 0x82849AA8 | `ReadReq_ProcessChunk` | process read chunk |
| 0x82849C00 | `ReadReq_LinkResources` | link resources in a read |
| 0x82849CB8 | `ReadReq_ApplyState` | release resources in package |
| 0x82849D78 | `ReadReq_ReleaseAll` | release all resources of a read |
| 0x82849E28 | `ReadReq_FindAll` | resolve all resources of a read |
| 0x82849EB8 | `ReadReq_UnloadAll` | notify unload of all resources |
| 0x82849F30 | `ReadReq_FreeAll` | free all resources of a read |
| 0x8284A010 | `ReadReq_StampTime` | timestamp from timebase |
| 0x8284A0D0 | `ReadReq_Retry` | retry a failed read |
| 0x8284A188 | `ReadReq_Finish` | finish read, free buffers |
| 0x8284A200 | `ReadReq_Pump` | read pump step |
| 0x8284A2E0 | `ReadReq_Step` | read step dispatch |
| 0x8284A368 | `NetCoop_GetGlobal` | returns 0x82E7DDF8 |

## Math library, streams and the ini reader

| Address | Name | What it does |
|---|---|---|
| 0x8284A388 | `Math_Dot` | float dot product of n |
| 0x8284A408 | `Math_MaxOfArray` | max of float array |
| 0x8284A488 | `Math_MaxOfArrayB` | max of float array (copy) |
| 0x8284A508 | `Math_MinMaxOfArray` | min and max of float array |
| 0x82853640 | `Quat_FromEulerX` | quaternion from angle about one axis (sin/cos half-angle) |
| 0x828536E8 | `Quat_FromEulerY` | quaternion from angle about second axis |
| 0x82853790 | `Quat_FromEulerZ` | quaternion from angle about third axis |
| 0x82853838 | `Quat_FromMatrix` | rotation matrix to quaternion (trace branches) |
| 0x82853E90 | `Quat_FromEulerXYZ` | compose three axis quaternions |
| 0x82853F20 | `Xform_ToRowsFromQuat` | build transform then rows |
| 0x82853F60 | `Math_AtanF` | float wrapper of 0x82861980 |
| 0x828540C0 | `Angle_WrapDelta` | wrapped angle difference (p2-p1) |
| 0x82854148 | `Vec3_IsFinite` | no component NaN/Inf |
| 0x828541A8 | `Vec3_ProjectT` | projection parameter of point on segment |
| 0x828544C0 | `Mat_FromQuat` | quaternion to 4x3 matrix |
| 0x82854778 | `Quat_Slerp` | spherical interpolation between quaternions |
| 0x82854A28 | `Quat_AxisAngleX` | degree-scaled half-angle quaternion, axis X |
| 0x82854AA0 | `Quat_RotateX` | rotate quaternion about X by angle |
| 0x82854B60 | `Quat_AxisAngleY` | degree-scaled half-angle quaternion, axis Y |
| 0x82854BD8 | `Quat_RotateY` | rotate quaternion about Y by angle |
| 0x82854C98 | `Quat_RotateZ` | rotate quaternion about Z by angle |
| 0x82854D58 | `Quat_Mul` | quaternion product |
| 0x82854DD0 | `Xform_Mul` | transform product |
| 0x82854F08 | `Frame_CounterTick` | frame counter 0x82E80660 ++ |
| 0x82854F20 | `FrameScratch_Reset` | clear per-frame scratch tables |
| 0x82855078 | `Vec3_DirTo` | normalized direction between points |
| 0x828550F0 | `Angle_LerpWrapped` | lerp angle with wrap |
| 0x82855188 | `Plane_SideSelect` | choose side by sign of normal z |
| 0x82855248 | `Vec3_RotateIntoFrame` | express vector in frame |
| 0x82855380 | `Aabb_SignedDistance` | signed distance point to box half-extents |
| 0x828553F0 | `Vec2_InCircleXZ` | XZ distance squared within radius |
| 0x82855440 | `Vec3_Normalize` | normalize vec3 (zero safe) |
| 0x82855488 | `Obb_ContainsPoint` | point inside oriented box (half 0.5) |
| 0x82855510 | `Xform_InverseVmx` | inverse transform (VMX) |
| 0x828556C8 | `Hash_FnvBytes` | byte hash seeded 0x811C9DC5 |
| 0x82855958 | `Mem_ZeroWords` | zero n words |
| 0x828559A8 | `Vec3_Copy` | copy three floats |
| 0x82855A30 | `Xform_RotateX` | rotate transform orientation (+0x10) about X |
| 0x82855A38 | `Xform_RotateY` | rotate transform orientation about Y |
| 0x82855A40 | `Xform_RotateZ` | rotate transform orientation about Z |
| 0x82855A80 | `Xform_ApplyQuat` | apply quaternion product |
| 0x82855B00 | `Xform_ToMatrix` | transform to matrix |
| 0x82855B58 | `Xform_FromPos` | identity rotation with position |
| 0x82855BA0 | `Xform_SetIdentityPos` | identity quaternion, copy position |
| 0x82855BE8 | `Xform_FromYawPitch` | build transform from yaw then pitch |
| 0x82855C60 | `Xform_Identity` | identity transform |
| 0x82855CE8 | `Xform_FromYaw` | build transform from yaw and position |
| 0x82855DA0 | `Quat_FromYawPitch` | yaw then pitch quaternion |
| 0x82855F48 | `Xform_InverseRotate` | rotate vector by inverse quaternion |
| 0x82856020 | `Xform_Invert` | invert transform (conjugate) |
| 0x828560D0 | `Vec3_Negate` | negate vec3 |
| 0x828560F8 | `Vec3_AddInPlace` | add vec3 |
| 0x82856130 | `Xform_LookAtUp` | transform composed with orientation |
| 0x82856220 | `Xform_TransformPoint` | point to world |
| 0x828562C0 | `Xform_InverseTransformPoint` | point to local |
| 0x82856320 | `Vec3_Sub` | subtract vec3 |
| 0x828563B8 | `Quat_FromDir` | (misnamed) inverts a transform (position, quaternion): conjugates the quaternion, turns the position back by it and negates it; see `StateOp_CreateObject` in [particles.md](particles.md) |
| 0x828564D0 | `Quat_FromDirUp` | (misnamed) composes two transforms: position a + a.turn(b), turn a.q * b.q |
| 0x82856870 | `Quat_FromTo` | shortest rotation between two directions |
| 0x828569A0 | `Xform_AlignUpTo` | align transform up then set position |
| 0x828569E8 | `Xform_LookAt` | look-at transform (VMX) |
| 0x82856BA0 | `Math_ClosestPointsLines` | closest points on two lines |
| 0x82856CB0 | `Math_InterceptPoint` | lead/intercept point for moving target |
| 0x82856E18 | `Aabb_Transform` | transform box bounds |
| 0x82856FD0 | `Str_AppendC` | append C string |
| 0x82857000 | `Str_Format` | string format into buffer |
| 0x82857058 | `Str_AppendN` | append up to n chars |
| 0x828570C0 | `Stream_SetFlag` | set flag bit byte +0x20 |
| 0x828570D0 | `Stream_Ctor` | base stream ctor |
| 0x82857100 | `MemStream_Ctor` | memory stream over buffer |
| 0x82857180 | `ByteStream_Ctor` | byte stream vtable 0x82857368 |
| 0x82857260 | `ByteStream_Seek` | seek from start/current |
| 0x828572A0 | `ByteStream_Pos` | position +0x10 |
| 0x828572D0 | `FileStream_ResetPos` | positions to -1 |
| 0x828572E0 | `Stream_VcallClose` | vtable +0x10 |
| 0x828572F8 | `Stream_AtEnd` | pos == size |
| 0x828573B0 | `Stream_ReadLine` | read token/line into buffer |
| 0x828574A8 | `ByteStream_Reserve` | grow buffer |
| 0x828574E0 | `FileStream_Ctor` | file stream ctor |
| 0x828575F8 | `FileStream_Dtor` | file stream dtor vtable 0x820774E0 |
| 0x828576A8 | `FileStream_Read` | buffered read |
| 0x828578A8 | `IniReader_Reset` | reset ini cursor |
| 0x828578D0 | `IniReader_Clear` | clear +0x418 |
| 0x828578E0 | `IniReader_FindKey` | find key in section |
| 0x82857970 | `IniReader_SkipSpace` | skip whitespace/comments |
| 0x82857A80 | `IniReader_ReadString` | read string value |
| 0x82857AC0 | `IniReader_ReadFloat` | read float value |
| 0x82857BE8 | `IniReader_ReadInt` | read int value |
| 0x82857C40 | `IniReader_NextLine` | next line into buffer |
| 0x82857DB0 | `IniReader_Open` | open file and index sections |
| 0x82857F78 | `IniReader_ReadKey` | find key and read |

## Generated helpers

| Address | Name | What it does |
|---|---|---|
| 0x82847F00 | `Vt82077000_DeletingDtor_82847F00` | deleting destructor (vtable 0x82077000) |
| 0x828488D8 | `Vt82077000_DeletingDtor_828488D8` | deleting destructor (vtable 0x82077000) |
| 0x82857368 | `Vt8207747C_DeletingDtor_82857368` | deleting destructor (vtable 0x8207747C) |
| 0x82857460 | `Vt8207747C_DeletingDtor_82857460` | deleting destructor (vtable 0x8207747C) |
| 0x82857858 | `DeletingDtor_82857858` | deleting destructor: runs 0x828575F8 then frees |
