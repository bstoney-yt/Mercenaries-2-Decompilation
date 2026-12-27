# Renderer: water, effects, decals, trees, terrain, lights and UI drawing

This page covers the 352 uncited functions of 0x821D0000-0x821FFFFF of
the Xbox 360 program: the sea and its waves, the effects manager and
effect renderer, decals, billboard trees, low-resolution and full
terrain meshes, scrub, the light manager, ribbons, roads, fonts and the
Scaleform UI renderer. With
[renderer-models-post-effects-and-fx.md](renderer-models-post-effects-and-fx.md)
every function of 0x821B0000-0x821FFFFF is now cited.

Round 60 (sea-wave read) adds one function outside the block,
0x82900FA0 `WaterVP_StaticInit`, and renames 0x821D7610 from
`WaterRender_FillVerts` to `WaterRender_PackWaves`: 11,036 to 11,037.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `renderb-2026-12-03`). Many names describe a role seen
from callers and strings and are **Inferred**; the summary marks what is
Traced.

## Summary

- Traced: **the sea's waves are code constants.** `Water_Init` 0x821D1370
  (from `Renderer_Create`, and again when a water resource loads without
  a sea) calls `Water_BuildWaves` 0x821D1B48, which builds **20 waves**
  into 0x82B7FF50 (20-byte records) with `WaterWave_Make` 0x821D10F8.
  Each wave is made from a direction angle (radians), a wavelength and an
  amplitude (always wavelength/100). Reading 0x82B56558 as the 8,192-entry
  sine table (round 51), the record holds k·sin(a), k·cos(a), 1/k, the
  amplitude and the angular speed ω = sqrt(9.18·k), where
  k = 2π/wavelength (deep-water waves with g = 9.18). The sea's highest
  rise is the sum of the amplitudes (0.8022 m), stored at 0x82B800E0.
- Traced: **sea height at a point.** `Water_SampleHeight` 0x821D1498
  (called by `Water_IsBelowSurface`) rejects points more than the summed
  amplitude above the water plane, then adds only the first wave:
  height = level - A1·cos(k1·(sin a1·x + cos a1·z) - ω1·t), with t from
  the water object (+0x870). The sign follows from the sine-table reading
  above (Inferred).
- Traced: water shaders `PgWaterVP`, `PgWaterVPOcc`, `PgWaterFP`
  (`Water_LoadShaders` 0x821D4D78) with parameters `FoamAlpha`,
  `SubDivParams`, `Waves`, `HeightScalingParams`, `ProjectParams`;
  textures `WaterHeight`, `WaterNormal`, `WaterFoamMask`,
  `WaterWakeProfile`, `WaterHeightMap`, `WaterClip`, `WaterReflection`,
  `WaterGradiant`.
- Traced: **half floats.** `Half_ToFloat` 0x821F6A00 and `Float_ToHalf`
  0x821F6AC8 are IEEE half conversions (with denormals, infinity and
  round-to-nearest on the way down); `RenderFrame_Setup` fills a
  65,536-entry lookup table with the first.
- Traced: shader names for the rest: effects `PgFXVP`/`PgFXFP` (and
  `R` variants), mesh combiner (decals) `PgMeshCombiner`, trees
  `PgBillboardTreeVP/FP` (`gBillboardData`, `gNumVertsPerModel`,
  `gWrapLighting`), `PgLowResTerrainVP`, `PgTerrainMeshVP`/`VP1D`,
  scrub `PgScrubVP`/`PgScrubVPNoTangent` (`AlphaVec`, `WindMatrix`,
  `WindParams`), ribbons `PgRibbonVP/FP`, roads `PgRoadVP`,
  `PgRoadShadowVP`, spline lines (`spline`, `points_count`, `prim`) and
  the UI (`PgScaleformStripVP`, `PgScaleformGlyphVP`; `Mvp`, `TexGen`,
  `CXMul`, `CXAdd`, `TextColor`, `SolidFillColor`). Profiling labels
  name `TerrainMeshRenderable::RenderShadow`, `::RenderZPass` and
  `PgLightManager::UpVis`.
- Inferred: `LightAnim_Eval` 0x821FA740 has four modes: hold off, hold
  on, fade out and fade in, lerping colour over a timer.

## The port today

| What | 360 | Rust |
|---|---|---|
| Sea waves | 20 fixed waves (table below), g = 9.18 | 8 invented waves, g = 9.81 (`m2-render/src/gpu/shader.rs` `WAVES`) |
| Sea height for physics | level + first wave only | not checked against this |
| Where there is sea | the level comes off the water heights at each point (0x821D28D8) | the same grid says where there is none, by whole 32 m cells ([gap note](gaps/sea-below-sea-level.md)) |

The 20 waves (angle in radians, wavelength and amplitude in metres):

| # | Angle | Wavelength | Amplitude |
|---|---|---|---|
| 1 | 0.319 | 14.52 | 0.1452 |
| 2 | -0.473 | 12.24 | 0.1224 |
| 3 | -0.297 | 6.54 | 0.0654 |
| 4 | -0.187 | 6.06 | 0.0606 |
| 5 | 0.627 | 5.04 | 0.0504 |
| 6 | 0.055 | 4.08 | 0.0408 |
| 7 | 0.209 | 3.66 | 0.0366 |
| 8 | -0.165 | 3.54 | 0.0354 |
| 9 | -0.627 | 3.24 | 0.0324 |
| 10 | -0.132 | 3.06 | 0.0306 |
| 11 | 0.638 | 2.82 | 0.0282 |
| 12 | -0.253 | 2.52 | 0.0252 |
| 13 | 0.011 | 2.34 | 0.0234 |
| 14 | -0.253 | 2.04 | 0.0204 |
| 15 | -0.990 | 2.04 | 0.0204 |
| 16 | 0.627 | 1.68 | 0.0168 |
| 17 | -0.825 | 1.50 | 0.0150 |
| 18 | -0.561 | 1.26 | 0.0126 |
| 19 | 0.022 | 1.08 | 0.0108 |
| 20 | 0.176 | 0.96 | 0.0096 |

Wave 15's amplitude is Traced (round 60): `Water_BuildWaves` loads no
new amplitude register before the 15th `WaterWave_Make` call, and
`WaterWave_Make` only reads that register, so wave 15 reuses wave 14's
amplitude constant, 0.0204 (0x820F9438). Its wavelength is reused from
wave 14 the same way (2.04, 0x820F943C). Its angle is -0.99
(0x820F9350).

### How the waves reach the shader (round 60)

Traced. The water object (0x82B80150) points at the wave table through
its +0x508 (`Water_Init` sets it to 0x82B7FF50). `WaterRender_DrawSurface`
0x821D7078 fills four vertex-shader constants of the global
`PgWaterVP` object (0x8327C464, built by `WaterVP_StaticInit`
0x82900FA0; the handles are bound by name in `WaterVP_BindParams`):

| Constant | Object offset | Size | Contents |
|---|---|---|---|
| `FoamAlpha` | +0x114 | 1 vec4 | (0.2, the value at 0x82B7D82C, -, -) |
| `SubDivParams` | +0x11C | 5 vec4 | 20 floats copied from the water object's +0x510 to +0x554 |
| `Waves` | +0x124 | **30 vec4** | all 20 waves, packed as below |
| `HeightScalingParams` | +0x12C | 1 vec4 | lo / s + 32, s, 1, 1 |

All 20 waves go to the shader in one draw; nothing splits them between
passes. `WaterRender_PackWaves` 0x821D7610 packs them four at a time
(waves 1-4, 5-8, 9-12, 13-16, 17-20). Each group takes six vec4 rows,
and each row holds one value for the group's four waves:

| Row | Value per wave |
|---|---|
| 0 | record +0x0 (k·sin a) |
| 1 | record +0x4 (the k·cos a term, sign as stored) |
| 2 | record +0x8 (1/k) |
| 3 | 3·k/2π, that is 3 / wavelength (2π read from 0x82B80748, 3.0 from 0x820C7A20) |
| 4 | amplitude (record +0xC) |
| 5 | phase ω·t: record +0x10 times the water clock (+0x870), computed on the CPU each frame |

Group g's rows are constants 6g to 6g+5 of `Waves`. Because the phase
is precomputed, the shader never sees ω or t on their own.

For `HeightScalingParams`, lo = level - (summed amplitude) and
hi = level + (summed amplitude), with the level from the sea object's
+0x58/+0x5C. The scale is s = (hi - lo) / 64.

Open: the shader microcode itself lives in `shaders.bin` (game data), so
how the vertex shader combines the rows is not read here. In particular,
what row 3 (3/wavelength) is used for, whether the sum is plain
(Gerstner or sine) and the sign convention all remain open.

### Foam and the water's edge (2026-12-16, #1517, #1518)

From the PC game's shader file (`PgWaterFP`), in our own words. The water
looked through is the scene's linear depth less the surface's, along the
view. Foam is laid at `0.85 x foam alpha x (1 - 0.33 x metres)`, its map
sampled twice (scales 0.1 and 0.15) over the world's place plus the
screen's bent by the wave (0.1 of the normal), lit by sun and ambient.
After it the whole surface fades to the scene behind it by
`1 - 0.95 x metres`. The port does the same. Not ported: the scene behind
bent by the wave (its refraction), the wakes' foam mask. Not checked: that
the Xbox 360's shader is the same.

## Port checklist

1. Replace the invented sea waves with the 20 waves above and g = 9.18,
   with all 20 in one pass. Pack them the way `Waves` does (groups of
   four, six rows: k·sin a, k·cos a, 1/k, 3/wavelength, amplitude, phase
   ω·t computed on the CPU).
2. Make buoyancy and splash height use level + first wave, with the
   summed-amplitude early-out.
3. Use the shader parameter list above as the inventory of terrain,
   tree, scrub, water and UI passes.

## Measurement

Coverage: 352 functions newly cited (349 named, tag
`renderb-2026-12-03`; `Decal_Construct`, `ResType820CB500_OnLevel` and
`ResType820CB8E8_OnLevel` already had names): 10,340 to 10,692 of
38,832 functions (26.63% to 27.53%). Every function of
0x821D0000-0x821FFFFF is now cited.

## Still open

- How the water vertex shader (in `shaders.bin`) combines the `Waves`
  rows, including the use of row 3.
- How long a tree's model takes to load once its object is made (the
  budget of `Trees_FrameUpdate` is read: up to 30 trees a frame, from up to
  6 species in turn; [leaves note](gaps/leaves-at-the-camera.md), which also
  shows that a "cell" in the `Trees_` names is one tree).

### How scrub goes with distance (2026-12-17, #1602)

- Draw 0x821F8878 draws a mesh's patch while the patch's view depth less its
  radius is within the mesh's second fade distance (plus 8 m).
- 0x821F8460 builds `AlphaVec` from the view and the two distances; the
  vertex shader hands `saturate(dot(AlphaVec, position))` to the pixel
  shader, and all three scrub pixel shaders (`PgScrubLightFP`,
  `PgDiffAmbOccFP`, `PgDiffSpecNormAmbOccFP`) multiply alpha by it.
- Read from the running game, a 50/70 m mesh's factor is 1 at 30 m of depth
  and 0 at 50 m: `clamp((start - depth) / (end - start), 0, 1)`. So grass is
  gone at the first distance, not the second.
- Cut-outs keep their alpha test, so they thin out; the others are blended
  while they fade.
- Ours: `ClumpMesh::depth_fade`, `MaterialDesc::depth_fade`. Differs: ours
  picks whole, fading or gone by clump, the 360 by patch; the pixels' alpha
  is the same.

## Every function (address and name)

0x821D02F8 `ScaleVP_BindParams`, 0x821D0338 `ScaleVP_Dtor`, 0x821D03B0 `ProjectFP_BindParamsB`, 0x821D03F0 `ProjectFP_DtorB`, 0x821D0468 `SunVP_BindParams`, 0x821D04C0 `SunVP_Dtor`, 0x821D09A0 `EnvRender_DeletingDtorB`, 0x821D10F8 `WaterWave_Make`, 0x821D11B0 `Water_FrameUpdate`, 0x821D12D8 `WaterSurf_SetPatchXform`, 0x821D1370 `Water_Init`, 0x821D1498 `Water_SampleHeight`, 0x821D16F8 `WaterSurf_AddPatch`, 0x821D1B48 `Water_BuildWaves`, 0x821D1E70 `Water_PointFromView`, 0x821D2048 `ResHandlerWater_DeletingDtor`, 0x821D20D8 `ResHandlerWater_Load`, 0x821D2650 `WaterSurf_ClipToView`, 0x821D2AB0 `WaterSurf_RayHeightA`, 0x821D2C70 `WaterSurf_RayHeightB`, 0x821D2F80 `WaterSurf_HeightAt`, 0x821D3060 `WaterVP_DtorA`, 0x821D30D8 `WaterFP_DtorA`, 0x821D3150 `WaterFP_DtorB`, 0x821D3210 `WaterSurf_FreePatches`, 0x821D3438 `WaterSurf_BuildGrid`, 0x821D35A0 `WaterSurf_Init`, 0x821D3708 `Water_BindTextures`, 0x821D38B8 `Water_BindFoamMask`, 0x821D3998 `Water_BindWakeProfile`, 0x821D3B78 `WaterSurf_UpdateWakes`, 0x821D3CA0 `WaterSurf_Draw`, 0x821D4278 `WaterSurf_Create`, 0x821D4AF8 `WaterSurf_WriteParams`, 0x821D4C88 `WaterVP_DtorB`, 0x821D4D00 `WaterFP_DtorC`, 0x821D4D78 `Water_LoadShaders`, 0x821D4E98 `WaterVP_BindParams`, 0x821D4F18 `WaterFP_BindParams`, 0x821D4F70 `WaterRender_Create`, 0x821D5358 `WaterRender_Destroy`, 0x821D55E8 `WaterRender_BuildMesh`, 0x821D58D0 `WaterRender_CreateTargets`, 0x821D5B10 `WaterRender_SwapBuffers`, 0x821D5CF8 `WaterRender_Draw`, 0x821D6708 `WaterRender_DrawReflection`, 0x821D6D20 `WaterRender_DrawUnderwater`, 0x821D7078 `WaterRender_DrawSurface`, 0x821D7610 `WaterRender_PackWaves`, 0x821D7AC8 `AtmoMgrBase_DeletingDtorC`, 0x821D86E8 `EffectsMgr_Release`, 0x821D8720 `EffectsMgr_Init`, 0x821D8988 `EffectsMgr_FreeParams`, 0x821D89C8 `EffectsMgr_Load`, 0x821D8D28 `Effect_CalcBounds`, 0x821D9028 `EffectsMgr_FrameEnd`, 0x821D9448 `EffectsMgr_Draw`, 0x821DA0E0 `Emit_PlaceInstance`, 0x821DAD88 `EffectsMgr_FreeAll`, 0x821DAF88 `EffectsMgr_InitTables`, 0x821DB4F0 `EffectsMgr_Head`, 0x821DB7D8 `EffectDef_FreeKeys`, 0x821DB900 `EffectDef_ReadKeys`, 0x821DC248 `EffectsMgr_Collect`, 0x821DC7C8 `EffectsMgr_CreateGlobal`, 0x821DCA68 `EffectsMgr_DeletingDtor`, 0x821DCAB8 `EffectsMgr_Dtor`, 0x821DCB18 `EffectsMgr_Update`, 0x821DD0D8 `EffectsMgr_Submit`, 0x821DF530 `Effect_FindParam`, 0x821DF598 `GenericLod_Insert`, 0x821DF600 `Effect_Kill`, 0x821DF710 `Effect_SortByDepth`, 0x821DFB30 `EffectKey_EvalCurve`, 0x821DFCF0 `EffectKey_EvalFade`, 0x821E0148 `Effect_SortPartition`, 0x821E0250 `EffectRec_Insert`, 0x821E0420 `EffectDef_Resolve`, 0x821E0570 `ResHandlerAAE0_DeletingDtor`, 0x821E05E8 `ResHandlerAAE0_Load`, 0x821E0890 `EffectDef_FindKey`, 0x821E0940 `EffectDef_DeletingDtor`, 0x821E0990 `EffectDef_Dtor`, 0x821E1A80 `EffectDef_ResetEmitter`, 0x821E1BC8 `EffectDef_ResetSystem`, 0x821E1E58 `EffectDef_ReadChunk`, 0x821E2768 `EffectDef_ReadCurves`, 0x821E2B88 `EffectDef_ReadVec`, 0x821E2C00 `EffectDef_ReadRange`, 0x821E2DD0 `FxFP_BindParams`, 0x821E2E10 `FxVP_Dtor`, 0x821E2E88 `FxFP_Dtor`, 0x821E2F00 `FxRenderer_Create`, 0x821E3080 `FxRenderer_DeletingDtor`, 0x821E30D0 `FxRenderer_Dtor`, 0x821E31E8 `FxRenderer_DrawBatch`, 0x821E37E8 `FxRenderer_Draw`, 0x821E3AC8 `FxRenderer_LoadShaders`, 0x821E3E88 `FxRenderer_SetBlend`, 0x821E4238 `FxRenderer_SortA`, 0x821E4450 `FxRenderer_SortB`, 0x821E46C8 `FxObj_DeletingDtorA`, 0x821E4710 `FxObj_DeletingDtorB`, 0x821E4758 `Fx_LodForCount`, 0x821E4788 `DecalMgr_DeletingDtor`, 0x821E47F0 `Decal_CollectTris`, 0x821E4A30 `Decal_AddTri`, 0x821E4A88 `Decal_ClipMesh`, 0x821E4DC0 `Decal_CanProject`, 0x821E4EB8 `Decal_PartAccepts`, 0x821E6590 `DecalMgr_FrameUpdate`, 0x821E6890 `DecalMgr_Age`, 0x821E7960 `DecalMgr_Expire`, 0x821E7AD0 `PtrList_PushC`, 0x821E7BC8 `PtrList_ClearF`, 0x821E7C68 `FxObj_DeletingDtorC`, 0x821E8608 `Decal_ProjectOnBody`, 0x821E8768 `Decal_CopyVerts`, 0x821E88E8 `DecalVP_Dtor`, 0x821E8960 `DecalFP_Dtor`, 0x821E89D8 `Decal_Construct`, 0x821E8BF0 `Decal_DeletingDtor`, 0x821E8C40 `Decal_Dtor`, 0x821E8D68 `Decal_Draw`, 0x821E9010 `Decal_Reset`, 0x821E9060 `Decal_BoxSize`, 0x821E90F8 `Decal_ClipEdge`, 0x821E91D0 `Decal_ClipTriPlane`, 0x821E9300 `Decal_ClipTri`, 0x821E99F8 `Decal_TriUv`, 0x821E9C20 `Decal_ProjectPoint`, 0x821E9D68 `Decal_TriBasis`, 0x821EA008 `Decal_TriNormal`, 0x821EA1B0 `Decal_BuildVerts`, 0x821EA4E0 `Decal_AddPart`, 0x821EA608 `MeshCombiner_Add`, 0x821EA788 `Decal_SizeOf`, 0x821EA888 `MeshEmit_CountTris`, 0x821EB2A8 `MeshEmit_PlaceTris`, 0x821EBCD8 `Xform_ToRows`, 0x821EBD80 `MeshCombinerVP_Dtor`, 0x821EBDF8 `MeshCombiner_Create`, 0x821EBEC8 `MeshCombiner_DeletingDtor`, 0x821EBF18 `MeshCombiner_Dtor`, 0x821EBFF0 `MeshCombiner_Draw`, 0x821ED050 `Decal_SetBuffers`, 0x821ED148 `Decal_UploadVerts`, 0x821ED270 `Color_PackScaled`, 0x821ED358 `Vmx_Stub821ED358`, 0x821ED670 `Vmx_Stub821ED670`, 0x821ED898 `Trees_BuildCell`, 0x821EDC48 `Trees_CellBounds`, 0x821EDE68 `BillboardVP_BindData`, 0x821EDEA8 `BillboardVP_BindVerts`, 0x821EDEE8 `BillboardFP_BindLighting`, 0x821EDF28 `BillboardVP_DtorA`, 0x821EDFA0 `BillboardFP_Dtor`, 0x821EE018 `BillboardVP_DtorB`, 0x821EE090 `Trees_InitSet`, 0x821EE178 `Trees_FreeSet`, 0x821EE248 `Trees_LoadShaders`, 0x821EE328 `Trees_BuildSet`, 0x821EF1F0 `Trees_DrawPrep`, 0x821EF2C0 `Trees_CellFade`, 0x821EF3E8 `Trees_DrawShadow`, 0x821EF668 `Trees_DrawMain`, 0x821EF8F0 `Trees_DrawCell`, 0x821EFA48 `Trees_DrawBillboards`, 0x821EFCB8 `Trees_SetCellParams`, 0x821EFF60 `Vmx_Stub821EFF60`, 0x821F0698 `Vmx_Stub821F0698`, 0x821F0770 `Vmx_Stub821F0770`, 0x821F08C8 `Trees_PointInCells`, 0x821F0938 `Trees_UpdateVisible`, 0x821F0D30 `Trees_ReleaseCell`, 0x821F0EC0 `Trees_ClearCell`, 0x821F0F48 `Trees_FindComponent`, 0x821F1038 `Trees_CellReady`, 0x821F11A0 `Trees_QueueCell`, 0x821F12B0 `Trees_GrowList`, 0x821F1398 `AtmoMgrBase_DeletingDtorD`, 0x821F13E0 `Trees_Flush`, 0x821F1410 `Trees_Init`, 0x821F1680 `Trees_Shutdown`, 0x821F1730 `Trees_LoadLevel`, 0x821F1840 `Trees_RequestRes`, 0x821F18B8 `Trees_FrameEnd`, 0x821F19D8 `Trees_Cull`, 0x821F1AD0 `Trees_DrawShadowPass`, 0x821F1C70 `Trees_DrawPass`, 0x821F1E38 `Trees_ReleaseAll`, 0x821F1EC8 `Trees_FrameUpdate`, 0x821F20D8 `Trees_SetBit`, 0x821F2188 `Trees_TestBit`, 0x821F2268 `Trees_RequestAll`, 0x821F22E0 `Trees_ReleaseUnused`, 0x821F23D0 `Vmx_Stub821F23D0`, 0x821F2848 `LowResTerrain_DeletingDtor`, 0x821F28D0 `ResRegLowResTerrain_Init`, 0x821F2A00 `LowResTerrain_Load`, 0x821F2C08 `LowResTerrain_Free`, 0x821F2CD8 `LowResTerrain_LoadShaders`, 0x821F2D38 `LowResTerrain_ReadChunk`, 0x821F3190 `LowResTerrain_ResetMap`, 0x821F31F0 `TerrainGuidMap_Insert`, 0x821F3328 `LowResTerrainRend_DeletingDtor`, 0x821F3378 `LowResTerrainRend_Dtor`, 0x821F33D0 `LowResTerrainRend_Ready`, 0x821F3418 `LowResTerrainRend_Draw`, 0x821F36F0 `LowResTerrainVP_Dtor`, 0x821F3768 `TerrainMesh_DeletingDtor`, 0x821F37D8 `TerrainMesh_Load`, 0x821F3F28 `TerrainMesh_Free`, 0x821F4018 `TerrainMesh_AllLoaded`, 0x821F4080 `TerrainMesh_CollectParts`, 0x821F4108 `TerrainMesh_AddRefParts`, 0x821F4158 `TerrainMesh_ReleaseParts`, 0x821F41A8 `ResType820CB500_OnLevel`, 0x821F4200 `TerrainMesh_LoadShaders`, 0x821F4598 `TerrainMesh_FreePatches`, 0x821F46E8 `TerrainMesh_ReadChunk`, 0x821F4AC8 `TerrainMesh_ReadPatches`, 0x821F5060 `TerrainMeshRend_DeletingDtor`, 0x821F50B0 `TerrainMeshRend_Dtor`, 0x821F5108 `TerrainMeshRend_Ready`, 0x821F5178 `TerrainMeshRendSet_DeletingDtor`, 0x821F51C8 `TerrainMeshRendSet_Dtor`, 0x821F53E8 `TerrainMeshRend_Draw`, 0x821F56C8 `TerrainMeshRend_RenderShadow`, 0x821F5990 `TerrainMeshRend_RenderZPass`, 0x821F5C70 `Decal_ClipToTerrain`, 0x821F6940 `TerrainMeshRend_Prepare`, 0x821F6A00 `Half_ToFloat`, 0x821F6AC8 `Float_ToHalf`, 0x821F6E90 `Chunk_ReadPackedVec`, 0x821F7180 `Chunk_ReadPackedScalar`, 0x821F7530 `Scrub_DeletingDtor`, 0x821F75E8 `ResRegScrub_Init`, 0x821F7848 `Scrub_Load`, 0x821F7C70 `ScrubPatch_Dtor`, 0x821F7E08 `Scrub_AllLoaded`, 0x821F7E78 `Scrub_CollectParts`, 0x821F7F08 `Scrub_AddRefParts`, 0x821F7F58 `Scrub_ReleaseParts`, 0x821F7FA8 `ResType820CB8E8_OnLevel`, 0x821F8068 `ScrubPatch_Init`, 0x821F8128 `ScrubPatch_Clear`, 0x821F8190 `Scrub_ReadChunk`, 0x821F83D0 `ScrubBase_DeletingDtor`, 0x821F8418 `ScrubRend_DeletingDtorA`, 0x821F8460 `Scrub_WindMatrix`, 0x821F8608 `ScrubRend_Create`, 0x821F8808 `ScrubRend_DeletingDtorB`, 0x821F8878 `ScrubRend_Draw`, 0x821F8CF0 `ScrubVP_Dtor`, 0x821F8D68 `ScrubVP_BindParams`, 0x821F8DD0 `LightRend_Init`, 0x821F8E48 `LightRend_DeletingDtorA`, 0x821F8F78 `LightMgr_GatherForBox`, 0x821F94B0 `LightMgr_UpdateVisible`, 0x821F95B8 `LightObjectRec_Insert`, 0x821F9620 `LightMgr_ApplyToModel`, 0x821F9798 `LightMgr_ApplyToModelB`, 0x821F9990 `LightSet_Clear`, 0x821F9AB0 `LightSet_Add`, 0x821F9B18 `PointLight_Create`, 0x821F9C78 `LightRend_DeletingDtorB`, 0x821F9E78 `SpotLight_Create`, 0x821FA028 `LightRend_DeletingDtorC`, 0x821FA070 `Light_UpdateRange`, 0x821FA128 `LightMgr_SunShadow`, 0x821FA350 `LightAnim_Start`, 0x821FA4A8 `LightAnim_Step`, 0x821FA740 `LightAnim_Eval`, 0x821FA8C0 `LightAnim_Apply`, 0x821FAAC0 `ProjectileRend_Create`, 0x821FABD0 `ProjectileRend_DeletingDtor`, 0x821FAC20 `ProjectileRend_Dtor`, 0x821FAC98 `ProjectileRend_Show`, 0x821FAD20 `RibbonVP_Dtor`, 0x821FAD98 `RibbonFP_Dtor`, 0x821FAE10 `Ribbon_Init`, 0x821FAF48 `Ribbon_DeletingDtor`, 0x821FAFB8 `Ribbon_TakeFree`, 0x821FB108 `Ribbon_PackColor`, 0x821FB248 `Ribbon_BuildVerts`, 0x821FB588 `Ribbon_Prepare`, 0x821FB5C8 `Ribbon_Step`, 0x821FB7F8 `Ribbon_SetSource`, 0x821FB918 `Ribbon_FrameEnd`, 0x821FB9E0 `Ribbon_ResetAll`, 0x821FBAA8 `Ribbon_AddPoint`, 0x821FBBD8 `Ribbon_CreatePool`, 0x821FBCA8 `RoadVP_Dtor`, 0x821FBD20 `RoadRend_Init`, 0x821FBE10 `RoadRend_DeletingDtor`, 0x821FBE60 `RoadRend_Dtor`, 0x821FBED0 `RoadRend_Draw`, 0x821FC450 `SplineRend_DrawA`, 0x821FC7F0 `SplineRend_DrawB`, 0x821FCB00 `SplineVP_BindParams`, 0x821FCF38 `ResHandlerBase_DeletingDtorE`, 0x821FCF80 `FontSet_AddRefParts`, 0x821FCFD0 `FontSet_ReleaseParts`, 0x821FD020 `Font_Load`, 0x821FD4F0 `Font_Free`, 0x821FD5C0 `Font_SetPage`, 0x821FD640 `Font_Dtor`, 0x821FD6C8 `Font_LinkAll`, 0x821FD7A0 `Font_GlyphAdvance`, 0x821FD820 `Font_FindGlyph`, 0x821FD890 `Font_Create`, 0x821FDA00 `FontRes_Dtor`, 0x821FDAF8 `Font_ReadGlyphs`, 0x821FE0A0 `UiRenderer_DeletingDtorA`, 0x821FE100 `UiRenderer_Init`, 0x821FE238 `UiRenderer_DeletingDtorB`, 0x821FE288 `UiRenderer_Dtor`, 0x821FE340 `UiRenderer_AddTexture`, 0x821FE370 `UiRenderer_ForEachTexture`, 0x821FE3D8 `UiTexture_Dtor`, 0x821FE490 `UiTexture_IsLoaded`, 0x821FE510 `UiTexture_Detach`, 0x821FE570 `UiTexture_Release`, 0x821FE638 `UiTexture_Update`, 0x821FE720 `PtrList_PushD`, 0x821FE818 `PtrList_Remove`, 0x821FE8F0 `PtrList_ClearG`, 0x821FE990 `UiRenderer_SetId`, 0x821FE9D0 `UiCacheEntry_DeletingDtor`, 0x821FEA20 `UiVP_BindTexGen`, 0x821FEA78 `UiVP_DtorA`, 0x821FEAF0 `UiVP_BindMvp`, 0x821FEB30 `UiVP_DtorB`, 0x821FEBA8 `UiFP_BindCxformA`, 0x821FEC00 `UiFP_DtorA`, 0x821FEC78 `UiFP_BindTextColor`, 0x821FECB8 `UiFP_DtorB`, 0x821FED30 `UiFP_BindCxformB`, 0x821FED88 `UiFP_DtorC`, 0x821FEE00 `UiFP_BindSolidFill`, 0x821FEE40 `UiFP_DtorD`, 0x821FF008 `UiRenderer_Create`, 0x821FF408 `UiRendererX_DeletingDtor`, 0x821FF458 `UiRendererX_Dtor`, 0x821FF540 `UiRenderer_LoadShaders`, 0x821FF620 `UiRenderer_SwapBuffers`, 0x821FF860 `UiRenderer_Flush`, 0x821FF8A8 `UiDraw_SelectShaders`, 0x821FF980 `UiDraw_SubmitIndexed`, 0x821FFBB8 `UiDraw_SubmitLineStrip`, 0x821FFD98 `UiDraw_SubmitGlyphs`.
