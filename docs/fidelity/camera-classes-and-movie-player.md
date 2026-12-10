# Camera class helpers, road path and the movie player

This page covers the uncited functions of 0x824B6000-0x824C9FFF of the
Xbox 360 program: the helpers around the camera classes already
described in [camera.md](camera.md), a road-following path, the
boundary effect, and the full-screen movie player. The camera updates
themselves (on-foot 0x824C5520, car preset, helicopter, tank, turret,
script) were cited earlier; this round names what was left around them.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `camera-2026-12-03`). Most names here come from the
class whose vtable or constructor uses the function and from the shape
of the code; treat a name as a pointer to read, not as a finding.

Camera classes (from earlier work): `CameraCarPreset` 0x820F01F0,
`CameraHelicopter` 0x820F0240, on-foot 0x820F0290, `CameraScript`
0x820F02E8, `CameraTank` 0x820F0338, `CameraTurret` 0x820F0390.

## Summary

- Traced: **boundary effect.** `Boundary_SetEffect` 0x824BE8A0 calls the
  Lua function `SetBoundaryEffect(on, amount)`. When on, the amount is
  the squared distance from the object to its anchor
  (`Boundary_DistanceSq` 0x824BE7F8) divided by 2.0 x a value held at
  +0x1ED8 of a global (0x831345C8), clamped to 0-1; when off it is 0.
  Callers include `Coop_CheckTether` and `PlayerSlot_PickTopLayers`.
  Inferred: this is the screen effect as a player strays toward the
  tether or play-area limit.
- Traced: **road path.** A path (global 0x831345CC) that walks the
  road graph: `RoadPath_Start` 0x824BA5C8 begins at the nearest
  junctions (`RoadGraph_NearestJunctions`), `RoadPath_Advance`
  0x824B9EF8 moves along it by speed x time, drops points behind and
  extends it (`RoadPath_Extend` 0x824BA6D8) whenever less than 200 m
  remain ahead. Points sit in a ring of 1,024. The car camera's
  functions 0x824C10E8 and 0x824C15C0 own it. Open: when the game uses
  it (Inferred: a camera that drives itself along roads).
- Traced: `Camera_PointOnScreen` 0x824B60B0 projects a point with the
  current camera and answers true when x and y are within -1..1 and
  depth within 0..1.
- Traced: **camera event queue** 0x831BAAE0 (`PgSysCamera`): the usual
  reader-bit queue (`CameraMgr_Subscribe` 0x824BB780,
  `CameraQueue_Read`/`RemoveReader`/`Compact`), read by
  `CameraMgr_Update`.
- Traced: `CameraState_Swap` 0x824BB4C0 keeps two copies of the camera
  state (0x70 bytes each) and flips between them, so the renderer reads
  last frame's while the game writes the next (called from the renderer
  at 0x821B9828).
- Traced: **movie player** (`PgXmvPlayerFP`, vtable 0x820F0134): loads
  its `PgXmvPlayerFP.sho` shader once, keeps per-movie Y, U and V
  textures (`Movie%1dTexY%1d` and so on), uploads each frame and draws
  it as a full-screen quad from `Hud_Draw2D`.
- Traced: `GpuFormat_BitFlag` 0x824B73F0 maps a format class 2-9 to one
  flag bit (4, 8, 0x10 and so on); used by the device code.

## The rest (recovered code)

- Camera layers: `CameraLayer_Set` 0x824B7DA0 (from
  `PlayerSlot_PickTopLayers`) switches the active camera, blending from
  the old one (`CameraLayer_Blend` 0x824B75C8).
- An unnamed camera class body (0x824BC878-0x824BDE40) that follows a
  physics body and checks whether the player rides a vehicle; Open.
- Per-class destructors, activation and message handlers for the six
  camera classes above, and the turret camera's aim-assist pull
  (0x824BADF8, 0x824BAF70; see camera.md, not ported).
- Havok serialisation helpers at the end of the block (0x824C9B18-0x824C9F40).

## The port today

| What | 360 | Rust |
|---|---|---|
| Boundary effect | Lua `SetBoundaryEffect(on, clamp(d²/(2k), 0, 1))` | not checked |
| Road path camera | 200 m look-ahead along the road graph | not found in the port |
| Movie player | XMV, YUV textures, full-screen quad | the port plays movies its own way (not compared) |

## Port checklist

1. Check the port's boundary effect amount against the formula above
   once the value at +0x1ED8 is read from data.

## Measurement

Coverage: 110 functions newly cited (all named, tag
`camera-2026-12-03`): 9,885 to 9,995 of 38,832 functions (25.46% to
25.74%). Every function of 0x824B6000-0x824C9FFF is now cited.

## Still open

- What the value at +0x1ED8 of global 0x831345C8 is (the tether or
  boundary radius).
- When the road path is used.
- The camera class body at 0x824BC878-0x824BDE40.

## Every function (address and name)

0x824B60B0 `Camera_PointOnScreen`, 0x824B6140 `MoviePlayer_Start`, 0x824B6200 `MoviePlayer_Tick`, 0x824B6310 `MoviePlayer_Ctor`, 0x824B63E8 `MoviePlayer_DeletingDtor`, 0x824B6448 `MoviePlayer_Draw`, 0x824B6518 `MovieObj_DeletingDtor`, 0x824B6560 `MoviePlayer_LoadShader`, 0x824B65E0 `MovieTextures_DeletingDtor`, 0x824B6630 `MovieTextures_Dtor`, 0x824B6688 `MoviePlayer_Update`, 0x824B6DE8 `MoviePlayer_Reset`, 0x824B6F60 `MoviePlayer_Stop`, 0x824B6FC8 `MoviePlayer_DrawQuad`, 0x824B7248 `MoviePlayer_UploadFrame`, 0x824B7310 `MoviePlayer_SetTextures`, 0x824B73F0 `GpuFormat_BitFlag`, 0x824B74C0 `GpuFormat_Info`, 0x824B75C8 `CameraLayer_Blend`, 0x824B7BF0 `CameraShakeRec_Copy`, 0x824B7C98 `CameraLayer_CanSwitch`, 0x824B7DA0 `CameraLayer_Set`, 0x824B80E0 `CameraMgr_ApplyShake`, 0x824B93A8 `Xform_Interpolate`, 0x824B9DF8 `RoadPath_Init`, 0x824B9EF8 `RoadPath_Advance`, 0x824BA1F8 `RoadPath_PointAt`, 0x824BA388 `RoadPath_Sample`, 0x824BA428 `RoadPath_Push`, 0x824BA558 `RoadPath_LengthAhead`, 0x824BA5C8 `RoadPath_Start`, 0x824BA6D8 `RoadPath_Extend`, 0x824BADF8 `TurretAssist_Target`, 0x824BAF70 `TurretAssist_Pull`, 0x824BB230 `CameraObj_DeletingDtor`, 0x824BB278 `CameraState_Publish`, 0x824BB4C0 `CameraState_Swap`, 0x824BB780 `CameraMgr_Subscribe`, 0x824BB818 `CameraMgr_Shutdown`, 0x824BBC20 `CameraRig_PointXform`, 0x824BBD88 `CameraRig_ClipDistance`, 0x824BBEA8 `CameraQueue_Read`, 0x824BC038 `CameraQueue_RemoveReader`, 0x824BC118 `CameraQueue_Compact`, 0x824BC1D0 `CameraModifiers_Init`, 0x824BC360 `ModeSlotA_DeletingDtor`, 0x824BC3A8 `ModeSlotB_DeletingDtor`, 0x824BC478 `CameraEye_Reset`, 0x824BC5D0 `CameraEye_SetVelocity`, 0x824BC710 `CameraEye_Position`, 0x824BC878 `CameraBody_Measure`, 0x824BC938 `CameraBody_WalkTarget`, 0x824BC9C0 `CameraBody_Update`, 0x824BCDE8 `CameraBody_Place`, 0x824BDB00 `CameraBody_VehicleOffset`, 0x824BDD50 `CameraBody_RideVehicle`, 0x824BDE40 `CameraBody_Step`, 0x824BE628 `CameraParams_Blend`, 0x824BE700 `CameraTarget_Value`, 0x824BE760 `CameraTarget_Position`, 0x824BE7F8 `Boundary_DistanceSq`, 0x824BE8A0 `Boundary_SetEffect`, 0x824BED68 `CameraSeat_ResetLook`, 0x824BF9A8 `CameraCarPreset_DeletingDtor`, 0x824BFBA8 `CameraCarPreset_Place`, 0x824BFDB0 `CameraCarPreset_Reset`, 0x824C03F0 `CameraCarPreset_Offset`, 0x824C06F0 `CameraCarPreset_Speed`, 0x824C0C70 `CameraCarPreset_Pitch`, 0x824C0EB8 `CameraCarPreset_Target`, 0x824C0FF0 `CameraCarPreset_Mass`, 0x824C10E8 `CameraCarPreset_SetFlags`, 0x824C1220 `CameraCarPreset_SetXform`, 0x824C1288 `CameraCarPreset_InitLimits`, 0x824C12F8 `CameraCarPreset_Update2`, 0x824C15C0 `CameraCarPreset_FollowPath`, 0x824C18A0 `CameraCarPreset_OnMessage`, 0x824C1BF0 `CameraHelicopter_DeletingDtor`, 0x824C1C50 `CameraHelicopter_Activate`, 0x824C2508 `Angle_WrapStep`, 0x824C25A0 `CameraOnFoot_DeletingDtor`, 0x824C2600 `CameraOnFoot_Activate`, 0x824C2890 `CameraOnFoot_TargetBearing`, 0x824C3C00 `CameraOnFoot_EaseAxis`, 0x824C48A0 `CameraOnFoot_LockPull`, 0x824C5CB8 `CameraOnFoot_ApplyStance`, 0x824C5FF0 `CameraOnFoot_Eye`, 0x824C6150 `CameraOnFoot_Defaults`, 0x824C6508 `CameraOnFoot_Reset`, 0x824C66B8 `CameraOnFoot_PostEvent`, 0x824C6C30 `CameraOnFoot_OnMessage`, 0x824C7200 `CameraScript_DeletingDtor`, 0x824C72E8 `CameraScript_Activate`, 0x824C7B08 `CameraScript_Step`, 0x824C8458 `CameraTank_Reset`, 0x824C84A0 `CameraTank_DeletingDtor`, 0x824C8638 `CameraTank_Activate`, 0x824C8B78 `CameraTurret_Eye`, 0x824C8C58 `CameraTurret_DeletingDtor`, 0x824C8CB8 `CameraTurret_Activate`, 0x824C96A0 `CameraTurret_Limits`, 0x824C9B18 `HkArray_PushA`, 0x824C9B88 `HkArray_PushB`, 0x824C9C00 `HkRefObjA_DeletingDtor`, 0x824C9C68 `HkHeader_Init`, 0x824C9CC0 `HkRefObjB_Ctor`, 0x824C9D60 `HkRefObjB_Dtor`, 0x824C9DF0 `HkRefObjB_Bind`, 0x824C9E60 `HkStream_ReadBlock`, 0x824C9F40 `HkStream_ReadObjects`.
