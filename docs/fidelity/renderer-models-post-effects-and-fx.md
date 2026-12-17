# Renderer: models, post effects and effect systems

This page covers the 260 uncited functions of 0x821B0000-0x821CFFFF of
the Xbox 360 program: the renderer's frame and render-thread callbacks,
the model loader and model renderables, the post-effect and shimmer
passes, rain, two particle-like effect systems, the dynamic path used by
roads and spawns, and a blended environment-state object.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `render-2026-12-03`). Many names here describe a role
seen from callers and data and are **Inferred**; the summary marks what is
Traced.

## Summary

- Traced: **renderer lifetime.** `RenderOwner_CreateRenderer` 0x821B9F20
  allocates a 0x2290-byte renderer and builds it with `Renderer_Create`
  0x821B6358, which sets up a critical section, the post-effect set
  (`PostFx_Create`), the shimmer pass (`Shimmer_Create`) and the
  composite pass (`Composite_Create`, shader `PgCompositeFP`).
  `Renderer_DrawScene` 0x821B7630 runs under that critical section.
- Traced: **render-thread callbacks.** Six small functions
  0x821B95F0-0x821B9828 are stored as data and installed by
  `RenderFrame_Setup` 0x821B9A10; the last (`RenderThread_EndFrame`)
  swaps the camera state (`CameraState_Swap`). `RenderFrame_Setup` also
  fills a 65,536-entry half-float to float table at 0x82ECB1F0 (from
  `Half_ToFloat` 0x821F6A00, see
  [renderer-water-trees-terrain-and-ui.md](renderer-water-trees-terrain-and-ui.md)).
- Traced: **render list phases.** `RenderList_BeginFrame` 0x821BA580
  (from `Game_FrameUpdate`) stores the frame time and resets a table of
  48-byte phase records; `RenderList_RunPhase` 0x821BA4C0 runs one phase.
  The render-thread callbacks run phases 0 and 4.
- Traced: **light pool.** `LightPool_Get` 0x821BAC30 lazily clears a pool
  of 256 slots; `LightPool_Add` refuses a light once 256 are held
  (slot index -1), and `LightPool_Remove` moves the last slot into the
  freed one.
- Traced: **post-effect targets.** `PostFx_Create` 0x821BC508 makes four
  downsampled targets at 1/2, 1/4, 1/8 and 1/16 of the scaled screen
  size.
- Traced: **shader parameter names** bound by the post passes:
  `imageParams`, `filterParams`, `dofParams`, `projectParams`,
  `MotionBlurConstantX/Y/W`, `MotionBlurVelo`, `adaptiveParams`,
  `minmaxAdaptiveParams`, `texSize`, `shimmerScale`, `rainVelocity`,
  `rainColor`, `rainCenter`, `rainFov`, `LocalToProj`, `LocalToView`,
  `ProjectParams`, `ViewToLocal`, `Darkness`, `cQuad0`-`cQuad8`,
  `tcoffAR`, `tcoffGB`, `weightsARGB`, `clampScaleShape`. The shimmer
  pass loads `PgShimmerFP` with textures `ShimmerTex%X` and
  `WaterGradiant`; the blob shadow loads `PgBlobShadowVP`/`FP`
  (`BlobShadow_Init` 0x821C70A8).
- Traced: **LOD fade.** `Renderable_LodFade` 0x821C0960 computes
  `1 - (lodDistance[i] - fadeStart) / fadeRange`. With flag bit 7 of the
  renderable set it returns that value; otherwise the result snaps to 0
  (below 1) or 1, so most models switch LOD without a cross-fade.
- Traced: **spatial grid cell box.** `SpatialGrid_CellBox` 0x821C5630
  maps a position and radius to a cell rectangle (grid half-size at
  0x83273BC4, cells per metre at 0x83273BC0), clamped to the grid. A box
  of up to 16 cells is stored by cell; a bigger one is marked "large"
  (-2) and kept on a separate list.
- Traced: **model loading.** `Model_LoadFromChunk` 0x821C14D0 hashes the
  names `bone_massive_1x1_a/_b` and `massive_1x1_a` once, then reads a
  model through `Model_ReadChunks` 0x821C26F0 (meshes, bones,
  hardpoints) and picks the first enabled LOD of 8.
  `Model_BoneXform` 0x821C2630 reads a 0xB0-byte bone record.
- Traced: **random keys.** `Rand_NextKeyed` 0x821BE7E0 steps the LCG
  (x·0x19660D + 0x3C6EF35F) twice and returns the two high halves joined
  and XORed with 0xC71C2830.
- Inferred: the dynamic path (`DynPath_*`, used by
  `DynRoad_FromHardpoints`, `ApproachPath_Set`, `SpawnBox_Place`,
  `RoadFollower_ProjectOnWindow` and `PointChain_Step`) is a polyline with
  cumulative lengths and nearest-point queries.
- Inferred: `EnvState_*` and `EnvRender_*` (0x821CCC00-0x821CFE58) are a
  blended environment state: three state blocks are lerped over a timer
  (`EnvState_Advance`), several values drift at a per-second rate, and a
  render target is created for it. Which visual (sky, clouds or weather)
  it drives is **Open**.

## The rest

Resource handlers on the 0x820C96C8 base (path, two unnamed kinds), the
chunk reader used by many loaders (`ChunkReader_*`), player-profile name
slots (8 slots at 0x82EC5600, saves named `%s_%s`), a visibility grid
(`VisGrid_*`), per-player overlay objects of 0xB10 bytes at 0x83133E44
updated each frame (`PlayerOverlay_FrameUpdate`), target markers
(`Marker_Set` from `Gun_UpdateTargetMarker`), winch rope tangents
(`Rope_ComputeTangents` from `Winch_BuildRope`), and two effect systems
with three update variants each (`FxSystem_*`, `FxSystem2_*`).

## The port today

| What | 360 | Rust |
|---|---|---|
| Model LOD switch | hard switch unless the model's fade flag is set | hard switch for every model (checked 2026-12-05: no LOD fade anywhere in the port); the few models with the fade flag do not fade yet |
| Lights per frame | pool of 256 | effects' lights capped at 256, the 257th refused (`m2_engine::lights::LIGHT_POOL`); the 48 nearest in view drawn, 8 to a pixel |
| Post passes | DOF, motion blur, adaptive exposure, shimmer, rain, composite | motion blur scale only (`combat.rs`) |

## Port checklist

1. Switch model LODs without a cross-fade unless the model asks for one.
2. Cap the light pool at 256 and refuse further lights.
3. Use the shader parameter list above as the inventory of post passes
   to rebuild.

## Measurement

Coverage: 260 functions newly cited (259 named, tag `render-2026-12-03`;
`Impact_ScatterDebris` already had its name): 10,080 to 10,340 of
38,832 functions (25.96% to 26.63%). Every function of
0x821B0000-0x821CFFFF is now cited.

## Still open

- What the environment-state object draws.
- The meaning of the three variants in each effect system.
- What `Renderer_CullScene` does with the visibility grid in detail.

## Every function (address and name)

0x821B00D8 `ResHandler99E8_Reset`, 0x821B0118 `ModelTables_Build`, 0x821B0610 `ModelTables_Free`, 0x821B06F8 `ModelTables_Group`, 0x821B07F0 `ModelTables_Link`, 0x821B08D8 `ModelTables_Finish`, 0x821B0AD0 `ModelTables_FillNode`, 0x821B0DB0 `ModelTables_FillAll`, 0x821B0F38 `ModelTables_Recurse`, 0x821B11B8 `IdList_Remove`, 0x821B1380 `Registry83651224_Notify`, 0x821B13E8 `Registry83651224_Query`, 0x821B1470 `ResHandler9954_DeletingDtorC`, 0x821B14B8 `ResRegPath_Init`, 0x821B1540 `ResHandlerPath_DeletingDtor`, 0x821B1590 `ResHandlerPath_Dtor`, 0x821B15F8 `ResHandlerPath_Load`, 0x821B1810 `DynPath_SetPoints`, 0x821B1DF0 `DynPath_Free`, 0x821B1E40 `DynPath_NearestPoint`, 0x821B2280 `DynPath_ProjectStart`, 0x821B2358 `DynPath_ProjectSegment`, 0x821B25B8 `DynPath_Build`, 0x821B2838 `DynPath_Reserve`, 0x821B2918 `DynPath_ComputeLengths`, 0x821B3548 `DynPath_SegmentDistance`, 0x821B38A8 `DynPath_PointAt`, 0x821B3970 `DynPath_LastIndex`, 0x821B3988 `ResHandler9A98_DeletingDtor`, 0x821B39D8 `ResHandler9A98_Dtor`, 0x821B3A40 `ResHandler9A98_Load`, 0x821B3BE8 `ResHandler9A98_Unload`, 0x821B3CF8 `ResHandler9AE8_DeletingDtor`, 0x821B3D68 `ResHandler9AE8_Unload`, 0x821B3DE8 `ResHandler9AE8_Load`, 0x821B4198 `Profile_ActiveSlot`, 0x821B4380 `Profile_BuildSaveName`, 0x821B4458 `Profile_ReleaseSlot`, 0x821B46E0 `ResHandlerBase_DeletingDtorD`, 0x821B47F0 `ChunkReader_Init`, 0x821B4870 `ChunkReader_EntryA`, 0x821B48C8 `ChunkReader_EntryB`, 0x821B4928 `ChunkReader_EntryData`, 0x821B49E0 `ChunkReader_EntryC`, 0x821B4A48 `RenderCtx_InitLists`, 0x821B4B40 `RenderCtx_FreeLists`, 0x821B5E88 `Vec4_CombineA`, 0x821B5ED0 `Vec4_CombineB`, 0x821B5F18 `ViewVolume_Init`, 0x821B5F98 `View_SegmentTest`, 0x821B6358 `Renderer_Create`, 0x821B64F0 `Renderer_Destroy`, 0x821B65F0 `Renderer_SubmitBatch`, 0x821B7630 `Renderer_DrawScene`, 0x821B7950 `Renderer_CullScene`, 0x821B8368 `Renderer_FlushQueue`, 0x821B8570 `ColorAnim_Evaluate`, 0x821B8960 `Renderer_FreeGrid`, 0x821B8A68 `VisGrid_CellRange`, 0x821B8B78 `VisGrid_CellOf`, 0x821B8BF8 `VisGrid_Unlink`, 0x821B8C90 `VisGrid_ClipBox`, 0x821B8EB0 `VisGrid_Query`, 0x821B92C8 `VisGrid_Update`, 0x821B93B8 `VisGrid_Insert`, 0x821B9538 `VisGrid_Remove`, 0x821B95F0 `RenderThread_PreFrame`, 0x821B9638 `RenderThread_Present`, 0x821B96A0 `RenderThread_Sound`, 0x821B9708 `RenderThread_Overlay`, 0x821B9758 `RenderThread_DrawMain`, 0x821B9828 `RenderThread_EndFrame`, 0x821B98F8 `AtmoMgrBase_DeletingDtorB`, 0x821B9940 `RenderThread_BeginScene`, 0x821B9A10 `RenderFrame_Setup`, 0x821B9EE0 `RenderOwner_FreeRenderer`, 0x821B9F20 `RenderOwner_CreateRenderer`, 0x821BA028 `RenderOwner_Shutdown`, 0x821BA0B8 `RenderFrame_InitView`, 0x821BA248 `RenderList_Execute`, 0x821BA4C0 `RenderList_RunPhase`, 0x821BA580 `RenderList_BeginFrame`, 0x821BA668 `RenderPass_DeletingDtor`, 0x821BA850 `RenderPass_DeletingDtorB`, 0x821BAC30 `LightPool_Get`, 0x821BAC88 `LightPool_Add`, 0x821BAD00 `LightPool_Remove`, 0x821BAE80 `Light_DeletingDtor`, 0x821BAED0 `ShaderParamSet_Clear`, 0x821BAF20 `Light_Dtor`, 0x821BAF98 `ShaderFP_DtorA`, 0x821BBA28 `PostFx_DeletingDtor`, 0x821BBA78 `PostFx_SetTarget`, 0x821BBB08 `PostFx_Dtor`, 0x821BC030 `PostFP_Dtor`, 0x821BC0A8 `PostFP_BindParams`, 0x821BC178 `AdaptFP_Dtor`, 0x821BC1F0 `AdaptFP_BindParams`, 0x821BC368 `TexSizeFP_Dtor`, 0x821BC3E0 `TexSizeFP_BindParams`, 0x821BC420 `Gpu_FormatBits`, 0x821BC498 `ParamBuf_WriteA`, 0x821BC508 `PostFx_Create`, 0x821BC838 `PostFxSet_DeletingDtor`, 0x821BC8C0 `PostFx_Resolve`, 0x821BC9C8 `PostFx_SetQuadParams`, 0x821BE7E0 `Rand_NextKeyed`, 0x821BE840 `Shimmer_Create`, 0x821BECC8 `Shimmer_DeletingDtor`, 0x821BED18 `Shimmer_Dtor`, 0x821BEE20 `Shimmer_Render`, 0x821BF130 `ShimmerFP_Dtor`, 0x821BF1A8 `ShimmerFP_BindParams`, 0x821BF200 `MotionBlurFP_Dtor`, 0x821BF278 `MotionBlurFP_BindParams`, 0x821BF2F8 `ParamBuf_WriteB`, 0x821BF368 `RainVP_Dtor`, 0x821BF3E0 `RainFP_Dtor`, 0x821BF9A8 `RainFP_BindParams`, 0x821BFA00 `RainVP_BindParams`, 0x821BFA68 `Composite_DeletingDtor`, 0x821BFAD8 `Composite_Create`, 0x821BFBE8 `EffectPass18C_DeletingDtor`, 0x821BFC38 `EffectPass18C_Dtor`, 0x821BFD58 `ProjectFP_Dtor`, 0x821BFDD0 `ProjectFP_BindParams`, 0x821BFE10 `Renderable_Init`, 0x821BFF28 `Renderable_DeletingDtor`, 0x821BFF70 `Renderable_UpdateBounds`, 0x821C0378 `Renderable_UpdateLights`, 0x821C0628 `Renderable_Prepare`, 0x821C06A0 `Renderable_SubmitShadow`, 0x821C0960 `Renderable_LodFade`, 0x821C09B8 `Renderable_CullFrustum`, 0x821C1080 `Renderable_IsVisible`, 0x821C1130 `Renderable_ResetXform`, 0x821C1208 `ModelInst_DeletingDtor`, 0x821C1278 `ResRegModel_Init`, 0x821C1388 `Model_GetShared`, 0x821C14D0 `Model_LoadFromChunk`, 0x821C1820 `Model_ForEachPart`, 0x821C1928 `Model_Free`, 0x821C1C00 `Model_AllLoaded`, 0x821C1C68 `Model_CollectParts`, 0x821C1CF0 `Model_ReleaseParts`, 0x821C1D40 `Model_AddRefParts`, 0x821C1F38 `Model_IsBoneAncestor`, 0x821C1FC0 `Model_BoneWorldXform`, 0x821C2100 `Model_CollectHardpoints`, 0x821C21F8 `Model_CountRefs`, 0x821C23D0 `Model_CollectBones`, 0x821C2630 `Model_BoneXform`, 0x821C26C8 `Handle_IsSet`, 0x821C26F0 `Model_ReadChunks`, 0x821C2D48 `Model_ReadMeshes`, 0x821C3318 `Model_ReadBones`, 0x821C3638 `Model_ReadHardpoints`, 0x821C3740 `Model_BuildStrips`, 0x821C38A8 `Model_TransformBounds`, 0x821C3958 `ModelVP_BindParams`, 0x821C39B0 `ModelVP_Dtor`, 0x821C3A28 `DarkFP_BindParams`, 0x821C3A90 `DarkFP_Dtor`, 0x821C3C88 `ModelRenderable_DeletingDtor`, 0x821C3CD8 `ModelRenderable_Dtor`, 0x821C3D48 `ModelRenderable_Bind`, 0x821C3FB0 `ModelRenderable_FreeBuffers`, 0x821C4108 `ModelRenderable_AddPart`, 0x821C41C8 `ModelRenderable_AllocBuffers`, 0x821C4380 `ModelRenderable_FindPart`, 0x821C4A08 `ModelRenderable_Draw`, 0x821C50C0 `ModelRenderable_DrawLod`, 0x821C5210 `ModelRenderable_Update`, 0x821C5630 `SpatialGrid_CellBox`, 0x821C57A8 `SpatialGrid_Place`, 0x821C5D38 `ModelRenderable_PlaceParts`, 0x821C60B0 `ModelRenderable_PrepareFrame`, 0x821C6508 `Model_CollectPartsUpTo`, 0x821C65A0 `Impact_ScatterDebris`, 0x821C70A8 `BlobShadow_Init`, 0x821C73D8 `RenderOwner_ReleaseSlots`, 0x821C74D0 `ModelRenderable_Setup`, 0x821C7758 `ModelRenderable_HidePartTree`, 0x821C7B30 `ModelRenderable_AllReady`, 0x821C7B98 `ModelRenderable_ClearPartState`, 0x821C7C18 `ModelRenderable_UpdateXforms`, 0x821C8290 `Model_NextLod`, 0x821C8390 `ModelRenderable_SizeOf`, 0x821C8538 `PtrList_ClearD`, 0x821C85D8 `PtrList_PushA`, 0x821C86E0 `PtrList_PushB`, 0x821C87D8 `PtrList_Erase`, 0x821C8890 `PtrList_ClearE`, 0x821C8930 `Vec_IsAllOne`, 0x821C89B0 `Renderable_SetXform`, 0x821C8A38 `SkinRenderable_Init`, 0x821C8B28 `SkinRenderable_DeletingDtor`, 0x821C8B68 `SkinRenderable_Dtor`, 0x821C8C20 `FxBatch_DrawA`, 0x821C8D98 `FxBatch_DrawB`, 0x821C8EF0 `FxSystem_DeletingDtor`, 0x821C8F40 `FxSystem_Dtor`, 0x821C8FB8 `FxSystem_Load`, 0x821C9268 `FxSystem_ReadChunk`, 0x821C9798 `FxDef_Dtor`, 0x821C98D0 `FxSystem_UpdateA`, 0x821C9BF0 `FxSystem_Emit`, 0x821C9CD8 `FxSystem_UpdateB`, 0x821CA040 `FxSystem_UpdateC`, 0x821CA398 `FxSystem_FreeArrays`, 0x821CA5D0 `FxSystem_LookupName`, 0x821CA638 `FxBase_DeletingDtor`, 0x821CA680 `Vec4_Zero`, 0x821CA698 `FxSystem2_Dtor`, 0x821CA728 `FxSystem2_Load`, 0x821CA998 `FxSystem2_ReadChunk`, 0x821CADD8 `FxSystem2_UpdateA`, 0x821CB1C8 `FxSystem2_UpdateB`, 0x821CB5F8 `FxSystem2_UpdateC`, 0x821CBA18 `FxSystem2_FreeArrays`, 0x821CBC30 `FxSystem3_DeletingDtor`, 0x821CBC90 `FxBatch_FillA`, 0x821CBD88 `FxBatch_FillB`, 0x821CBED0 `FxBatch_Emit`, 0x821CBF58 `Marker_DeletingDtor`, 0x821CBFA0 `Marker_Set`, 0x821CC130 `Marker_DeletingDtorB`, 0x821CC178 `MarkerRes_Dtor`, 0x821CC210 `PlayerOverlay_FrameUpdate`, 0x821CC398 `PlayerOverlay_ShowA`, 0x821CC408 `PlayerOverlay_CreateAll`, 0x821CC5B0 `Marker_DeletingDtorC`, 0x821CC5F8 `PlayerOverlay_DeletingDtor`, 0x821CC658 `PlayerOverlay_ShowB`, 0x821CC6F8 `MarkerBuf_DeletingDtor`, 0x821CC7B8 `Rope_SamplePoint`, 0x821CC8D0 `Rope_ComputeTangents`, 0x821CCC00 `EnvState_InitDefaults`, 0x821CD518 `EnvState_Reset`, 0x821CD5E8 `EnvState_Copy`, 0x821CD6A8 `EnvState_Clamp`, 0x821CD800 `EnvState_Advance`, 0x821CD8E0 `EnvDome_Create`, 0x821CDAD8 `EnvDome_DeletingDtor`, 0x821CDB28 `EnvDome_Dtor`, 0x821CDEF8 `EnvPass_DeletingDtor`, 0x821CDF68 `QuadVP_BindParams`, 0x821CE070 `QuadVP_Init`, 0x821CE100 `QuadVP_Dtor`, 0x821CE178 `QuadFP_BindParams`, 0x821CE270 `QuadFP_Dtor`, 0x821CE2E8 `BlurFP_BindParams`, 0x821CE368 `BlurFP_Dtor`, 0x821CE3E0 `Env_CreateTarget`, 0x821CE8B0 `EnvRender_DeletingDtor`, 0x821CE900 `EnvRender_Dtor`, 0x821CEA28 `EnvRender_ComputeBasis`, 0x821CEDD0 `EnvRender_DrawA`, 0x821CF750 `EnvRender_DrawB`, 0x821CFE58 `EnvRender_Update`.

