# Engine core: memory, shaders, draw lists and the file cache

This page covers 292 of the 386 uncited functions of 0x82560000-0x8257FFFF
of the Xbox 360 program: the engine's memory allocator and device heaps,
the shader library and shared shader constants, the primitive draw list,
GPU vertex/index buffers, and the file layer (DVD cache, the `cache:`
partition and Xbox system wrappers). The other 94 functions
(0x82560010-0x82565D08) belong to the EA online SDK (matchmaking
"PlayNow" options) and are skipped as third-party networking.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `core-2026-12-03`). Many names describe a role seen
from callers and strings and are **Inferred**; the summary marks what is
Traced.

## Summary

- Traced: **the allocator.** `Mem_Alloc` 0x82574E88 and `Mem_Free`
  0x82574FA8 are the engine's allocation pair, called from nearly every
  system. `Mem_Alloc` takes a heap index, flags, size, alignment and a
  tag. A size of 0 returns the non-null value 1, and `Mem_Free` ignores 0
  and 1. With no alignment given it uses the heap's default, halved while
  it exceeds the size. Small requests go to a small-block heap
  (0x82DE8600, `SmallHeap_Alloc`) when that heap is enabled and the heap
  allows it; everything else goes to the heap's arena under one critical
  section. `Mem_Free` finds the owning arena by address range. The arena
  reports `out of headers` or `out of memory` on failure
  (`Heap_Header` 0x8257AA80).
- Traced: **device heaps** (`DeviceHeap_*`, string `DeviceHeap`) hold GPU
  textures and buffers, with free lists, relocation and per-frame
  defragmentation steps.
- Traced: **shader library.** `Shaders_LoadAll` 0x8256FA68 loads
  `\shaders.bin` and looks up every shader by name: blur, antialiasing,
  and the mesh and skin vertex shaders in variants (no tangent, no
  colour, morph, refract, ambient wind, fast). Shared vertex constants
  (`ShaderVP_FindConstants` 0x8256F0E8): `objectData`, `LocalToWorld`,
  `PrevLocalToWorld`, `viewContextData.ViewProj`, `BoneMatrixArray`,
  `InvViewport`, `UVMatrix`, `BlendWeight`, `globalLightData`,
  `atmosphereData.ScatteringTermMultiplier`, `ObjectIDScaleArray`,
  `WindMatrix`. Shared pixel constants (`ShaderFP_FindConstants`
  0x8256F3C8): `materialData`, `globalLightData`, `numPointLights`,
  `numSpotLights`, `pointLights`, `spotLights`, `cameraPos`, `viewport`.
- Traced: **primitive draw list.** Profiling labels name
  `PgPrimitive::Reset`, `::AssignKeys()`, `::Sort(list)`, `::Sort()` and
  `::SubmitToGPU` (`Prim_Reset` 0x8256A650, `Prim_AssignKeys` 0x8256B168,
  `Prim_SortList` 0x8256B260, `Prim_Sort` 0x8256B410, `Prim_SubmitToGpu`
  0x8256BBA8): draws are keyed, sorted and then submitted.
  `Gpu_LoadDefaultCubemap` loads `global_defaultcubemap`.
  `Prim_SubmitToGpu` binds it to sampler 13 (the shaders'
  `reflectionMap`) at the start of every submission, so it is what every
  reflective model mirrors, indoors and out. Ported 2026-12-17 (#1532):
  `RenderBackend::set_reflection_map`, added to the lit colour in display
  values as the shaders add it. A clear reflective layer blends as on the
  game's display-value frame (`over_display`: exact over black and white,
  approximate between, since our frame holds linear light). Marker models blend
  on display values too ([gap note](gaps/objective-circle-opacity.md));
  other blended surfaces (smoke, unshiny glass) still blend in linear light.
- Traced: **file cache.** Reads go through a DVD cache (`DvdCache`)
  that can copy files to the `cache:` partition (`cache:\$cache$\spc`,
  `cache:\$cache$\dir`); `Install_CacheFile` 0x8257EA08 is called by
  `Install_CacheWads`. `Dvd_IsBootXex` checks for `game:\default.xex`.
- Traced: `Time_ReadTicks` 0x8257B5C0 reads the time base register;
  `Sys_MemQuery` 0x8257B830 reports memory statistics.

## The port today

| What | 360 | Rust |
|---|---|---|
| Memory | heap index + small-block heap + arenas | Rust ownership (`m2-mem`); no need to copy |
| Shader variants | mesh/skin x tangent/colour/morph/wind/refract | not compared |
| Draw order | keyed sort of all primitives | not compared |

## Port checklist

1. Nothing to port for the allocator; keep `m2-mem`.
2. Use the shared constant names above as the checklist for what every
   mesh and skin shader receives (bones, previous transform for motion
   blur, wind, atmosphere scattering, point and spot light lists).

## Measurement

Coverage: 292 functions newly cited (291 named, tag `core-2026-12-03`;
`ResParts_SetAsset` already had its name): 10,692 to 10,984 of 38,832
functions (27.53% to 28.29%). The 94 EA SDK functions of
0x82560010-0x82565D08 stay uncited on purpose.

## Still open

- The draw key's bit layout in `Prim_AssignKeys`.
- Which heap index each subsystem uses.

## Every function (address and name)

0x82565F00 `ShaderLib_FindByHash`, 0x82565F80 `ShaderLib_DeletingDtor`, 0x82566BB8 `Gpu_ResolveFrame`, 0x82566CF0 `Gpu_BeginFrame`, 0x82566D60 `Gpu_NextFrameContext`, 0x82566DD0 `Gpu_Shutdown`, 0x82566EF8 `Gpu_WaitForFrame`, 0x82566FC8 `Gpu_ClearDepth`, 0x82567028 `Gpu_CreateTarget`, 0x82567148 `Gpu_DrawFullscreenQuad`, 0x82567418 `Gpu_ApplyViewport`, 0x825675F0 `Gpu_SetupViewTargets`, 0x82567A28 `Gpu_BindTargetSet`, 0x82568080 `View_BuildFrustum`, 0x82568478 `View_SphereVisible`, 0x825685F8 `View_SetupShadowCascade`, 0x82568748 `View_BoxInFrustum`, 0x82568868 `View_SetMatrices`, 0x82568988 `View_TestBounds`, 0x82568AC8 `View_ClassifyBox`, 0x82568EA0 `View_PointVisible`, 0x82569010 `View_SubmitVisible`, 0x82569B80 `View_BuildShadowSplit`, 0x8256A0B0 `View_SetShadowMatrix`, 0x8256A378 `View_GetViewport`, 0x8256A440 `Gpu_SetStreamSource`, 0x8256A488 `Gpu_SetTexture`, 0x8256A518 `Prim_ResetFrame`, 0x8256A650 `Prim_Reset`, 0x8256AC98 `Prim_AllocKey`, 0x8256AD90 `Prim_KeyForTexture`, 0x8256ADE8 `Prim_SetDrawKey`, 0x8256AE80 `Prim_AddBatch`, 0x8256AF40 `Prim_Add`, 0x8256B168 `Prim_AssignKeys`, 0x8256B260 `Prim_SortList`, 0x8256B410 `Prim_Sort`, 0x8256BBA8 `Prim_SubmitToGpu`, 0x8256C8B0 `Prim_SetIndexBuffer`, 0x8256C960 `Prim_SetVertexDecl`, 0x8256CA70 `Prim_SetVertexBuffer`, 0x8256CAE0 `Prim_SetBlendMode`, 0x8256CC38 `Prim_ApplyMaterial`, 0x8256D410 `ViewSet_Dtor`, 0x8256D668 `Gpu_LoadDefaultCubemap`, 0x8256D740 `Prim_SubmitTimed`, 0x8256D808 `Gpu_DrawOverlays`, 0x8256D950 `Renderable_InitPrim`, 0x8256DC98 `Prim_ReleaseBuffers`, 0x8256E338 `ResHandleSet_Init`, 0x8256E5A0 `ResHandleSet_Load`, 0x8256E7D8 `ResHandleSet_Clear`, 0x8256E860 `ResHandleSet_Unregister`, 0x8256E908 `ResHandleSet_Register`, 0x8256E9D0 `ResParts_SetAsset`, 0x8256EB60 `ResHandleSet_AllLoaded`, 0x8256EC18 `ResHandleSet_Collect`, 0x8256ECE8 `ShaderObj_DeletingDtor`, 0x8256ED30 `Shader_Load`, 0x8256ED98 `ShaderFP_Dtor`, 0x8256EE10 `ShaderVP_Release`, 0x8256EE28 `ShaderVP_InitBase`, 0x8256EED0 `ShaderVP_Dtor`, 0x8256EF60 `ShaderVP_FindConstants`, 0x8256F0E8 `ShaderVP_BindCommon`, 0x8256F240 `ShaderFP_FindConstants`, 0x8256F3C8 `ShaderFP_BindCommon`, 0x8256F4A8 `ShaderParam_Bind`, 0x8256F788 `ShaderParam_LookupHash`, 0x8256F800 `Gpu_Init`, 0x8256F928 `ShaderLibSet_DeletingDtor`, 0x8256F978 `ShaderLibSet_Dtor`, 0x8256FA68 `Shaders_LoadAll`, 0x825716F8 `Gpu_SetShaderConstants`, 0x825718C0 `DepthAaFP_Dtor`, 0x82571938 `DepthAaFP_BindParams`, 0x825719B8 `Occlusion_CreateMaterial`, 0x82571BB8 `Gpu_CreateDefaultMaterials`, 0x82571DC8 `Gpu_ResetFrameState`, 0x82571ED8 `Gpu_DrawMeshA`, 0x82572748 `Gpu_DrawMeshB`, 0x82572E98 `Gpu_DrawMeshC`, 0x82573190 `Gpu_SetLightConstants`, 0x82573768 `Shimmer_ComputeScale`, 0x82573830 `VertexBuf_DeletingDtor`, 0x82573880 `VertexBuf_Dtor`, 0x825738F0 `VertexBuf_Alloc`, 0x82573978 `VertexBuf_Lock`, 0x825739E8 `VertexBuf_LockAt`, 0x82573A58 `VertexBuf_Unlock`, 0x82573AB0 `VertexBuf_Create`, 0x82573B18 `VertexBuf_Init`, 0x82573BC8 `IndexBuf_Free`, 0x82573C28 `IndexBuf_Unlock`, 0x82573C88 `IndexBuf_Lock`, 0x82573CE8 `Gpu_BindStreams`, 0x82573D68 `GpuBuf_CreateFrom`, 0x82573EE0 `GpuBuf_Read`, 0x82574008 `TexLoad_FromChunkA`, 0x825740B0 `TexLoad_FromChunkB`, 0x82574158 `DynBufSet_InitA`, 0x82574210 `DynBufSet_Init`, 0x825742F0 `DynBufSet_Free`, 0x82574418 `DynBufSet_Reserve`, 0x82574478 `DynBufSet_Begin`, 0x825744E0 `DynBufSet_End`, 0x82574548 `DynBufPool_Create`, 0x82574600 `DynBufPool_Free`, 0x825746B0 `TexHandle_Alloc`, 0x82574730 `TexHandle_Free`, 0x825747B0 `ShadowBuffer_Init`, 0x82574920 `Gpu_SetShadowSampler`, 0x82574A10 `Gpu_SetLightTextures`, 0x82574B50 `Gpu_SetLightSamplers`, 0x82574C40 `BlurFP_DtorB`, 0x82574CB8 `BlurFP_BindScale`, 0x82574CF8 `TexObj_DeletingDtorA`, 0x82574D40 `TexObj_DeletingDtorB`, 0x82574D88 `Mem_ReallocLarge`, 0x82574E88 `Mem_Alloc`, 0x82574FA8 `Mem_Free`, 0x82575080 `Mem_ReadIni`, 0x82575208 `Mem_ReleaseReadBuffer`, 0x82575270 `Clock_Tick`, 0x82575430 `Mem_AllocDefault`, 0x82575450 `Mem_AllocAligned`, 0x82575478 `Mem_FreeThunkB`, 0x82575480 `Mem_SetupPools`, 0x825758F8 `Chunk_ReadPacked`, 0x82575CC0 `DeviceHeap_DeletingDtorA`, 0x82575D10 `DeviceHeap_Map`, 0x82575DB0 `DeviceHeap_Alloc`, 0x82575FD8 `DeviceHeap_FindFree`, 0x82576148 `DeviceHeap_Span`, 0x825761D0 `DeviceHeap_Init`, 0x82576290 `DeviceHeap_DeletingDtorB`, 0x825762E0 `DeviceHeap_Dtor`, 0x825763D8 `DeviceHeap_AllocBlock`, 0x82576530 `DeviceHeap_Compact`, 0x825766F8 `DeviceHeap_RegionOf`, 0x82576748 `DeviceHeap_BlockSize`, 0x825767F8 `DeviceHeap_Used`, 0x82576870 `DeviceHeap_Owns`, 0x82576908 `DeviceHeapReq_Init`, 0x82576980 `DeviceHeapReq_Queue`, 0x82576A28 `DeviceHeapReq_Cancel`, 0x82576AD0 `DeviceHeap_FrameUpdate`, 0x82577308 `DeviceHeap_Create`, 0x82577468 `DeviceHeap_IndexOf`, 0x825774B0 `DeviceHeap_AllocTexture`, 0x82577520 `DeviceHeap_FreeTexture`, 0x82577580 `DeviceHeap_FreeBuffer`, 0x82577600 `DeviceHeap_DropMips`, 0x825776D0 `DeviceHeap_Lock`, 0x82577738 `DeviceHeap_Lock2`, 0x825777E8 `DeviceHeap_FrameEnd`, 0x825778F8 `DeviceHeap_Release`, 0x82577938 `DeviceHeap_FindName`, 0x825779A8 `DeviceHeap_Rename`, 0x82577A58 `DeviceHeap_SizeFor`, 0x82577B20 `DeviceHeap_MoveBlock`, 0x82577CB0 `DeviceHeap_Relocate`, 0x82577E10 `DeviceHeap_Defrag`, 0x82577F60 `DeviceHeap_DefragStep`, 0x82578060 `FreeList_Find`, 0x825780C0 `FreeList_Insert`, 0x82578448 `FreeList_SplitA`, 0x82578598 `FreeList_SplitB`, 0x82578850 `FreeList_MergeA`, 0x82578950 `FreeList_Index`, 0x825789A8 `FreeList_Place`, 0x82578CD0 `FreeList_SplitC`, 0x82578E20 `FreeList_SplitD`, 0x825790D8 `FreeList_MergeB`, 0x825791D8 `FreeList_LinkA`, 0x82579280 `FreeList_UnlinkA`, 0x825794A0 `FreeList_LinkB`, 0x82579548 `FreeList_UnlinkB`, 0x82579770 `Heap_TakeBlock`, 0x82579848 `Heap_PutBlock`, 0x825798D0 `Heap_DestroyBlock`, 0x82579A40 `Heap_GrowBlock`, 0x82579D38 `Heap_Return`, 0x82579DE8 `Heap_CreateArenas`, 0x8257A2A0 `SmallHeap_Alloc`, 0x8257A388 `SmallHeap_Free`, 0x8257A470 `SmallHeap_Bucket`, 0x8257A518 `Heap_FreeChain`, 0x8257A580 `Heap_FindFit`, 0x8257A610 `Heap_FindRange`, 0x8257A758 `Heap_FreeA`, 0x8257A8F0 `Heap_Shrink`, 0x8257A998 `Heap_AllocA`, 0x8257AA80 `Heap_Header`, 0x8257AD40 `Heap_MergeNeighbours`, 0x8257AF70 `Heap_SplitBlock`, 0x8257B060 `Heap_Reset`, 0x8257B138 `Gpu_CopyBuffer`, 0x8257B230 `Gpu_WriteBuffer`, 0x8257B2E0 `Mem_Realloc`, 0x8257B5C0 `Time_ReadTicks`, 0x8257B5E0 `Mem_Move`, 0x8257B790 `Mem_QueryHeap`, 0x8257B818 `Sys_NopA`, 0x8257B828 `Sys_NopB`, 0x8257B830 `Sys_MemQuery`, 0x8257B8B0 `Sys_NopC`, 0x8257B8B8 `Sys_NopD`, 0x8257B8C0 `Sys_NopE`, 0x8257B8E0 `Sys_NopF`, 0x8257B8E8 `Sys_NopG`, 0x8257B8F0 `Sys_DirtyDiscError`, 0x8257B910 `Sys_Exit`, 0x8257B920 `Xam_UserSignedIn`, 0x8257B968 `Xam_ReadProfileA`, 0x8257B9E0 `Xam_ReadProfileB`, 0x8257BA68 `Xam_ReadProfile`, 0x8257BA70 `Sys_NopH`, 0x8257BA78 `Sys_NopI`, 0x8257BA80 `Xam_ShowUi`, 0x8257BB10 `Xam_WriteProfileA`, 0x8257BB98 `Xam_UserXuid`, 0x8257BBE8 `Sys_NopJ`, 0x8257BC00 `Xam_ProfileSettings`, 0x8257BC98 `Xam_OverlappedResult`, 0x8257BCC0 `Xam_CreateContent`, 0x8257BD60 `Xam_ContentOpA`, 0x8257BDE8 `Sys_NopK`, 0x8257BDF0 `Sys_NopL`, 0x8257BDF8 `Sys_NopM`, 0x8257BE00 `Sys_NopN`, 0x8257BE08 `Sys_NopO`, 0x8257BE10 `Xam_ContentOp`, 0x8257BE50 `Xam_EnumerateContent`, 0x8257C048 `Xam_CreateListener`, 0x8257C088 `Path_ToDevice`, 0x8257C180 `Cache_MountPartition`, 0x8257C2C8 `Cache_DirPath`, 0x8257C390 `Cache_OpenEntry`, 0x8257C410 `Cache_Format`, 0x8257C5A0 `FileTable_Free`, 0x8257C618 `FileTable_Link`, 0x8257C688 `FileTable_GrowA`, 0x8257C800 `FileTable_GrowB`, 0x8257C8F0 `File_Alloc`, 0x8257C9C0 `File_Release`, 0x8257CA68 `File_ReadCached`, 0x8257CB88 `FileOps_ReadA`, 0x8257CC38 `FileOps_ReadB`, 0x8257CCE8 `FileOps_ReadC`, 0x8257CD98 `File_PathEq`, 0x8257CDE8 `File_MatchName`, 0x8257CEF0 `File_ReadPath`, 0x8257CF98 `File_ReadWithRetry`, 0x8257D040 `Io_SetPriority`, 0x8257D0B0 `Io_Push`, 0x8257D128 `Io_Signal`, 0x8257D1F0 `Io_Seek`, 0x8257D2D0 `Io_SumQueue`, 0x8257D3B0 `Io_PickNext`, 0x8257D4A0 `Image_OpenDevice`, 0x8257D608 `DvdCache_Flush`, 0x8257D7A8 `Dvd_CheckPath`, 0x8257D860 `Dvd_IsBootXex`, 0x8257D910 `Io_ReadAt`, 0x8257D9D0 `Cache_Find`, 0x8257DAB0 `Io_WaitIdle`, 0x8257DB48 `Cache_LoadIndex`, 0x8257DD00 `Io_Close`, 0x8257DD90 `Cache_Store`, 0x8257DE88 `Io_AddRef`, 0x8257DEE0 `Io_Release`, 0x8257DF38 `Io_ForEach`, 0x8257E040 `Cache_Evict`, 0x8257E140 `DvdCache_Read`, 0x8257E3B0 `DvdCache_Write`, 0x8257E5E0 `Io_ReadBlock`, 0x8257E808 `Io_ReadRange`, 0x8257EA08 `Install_CacheFile`, 0x8257EA70 `DvdCache_Pump`, 0x8257ED60 `DvdCache_Stop`, 0x8257ED98 `Io_Open`, 0x8257EEB8 `Cache_OpenFile`, 0x8257F168 `Cache_Next`, 0x8257F218 `Cache_Lookup`, 0x8257F360 `Cache_Scan`, 0x8257F5D8 `Io_WriteRange`, 0x8257F680 `DvdCache_Close`, 0x8257F810 `Io_OpenPath`, 0x8257F980 `Cache_Copy`, 0x8257FAE0 `Cache_ReadEntry`, 0x8257FEB0 `Io_Read`.
