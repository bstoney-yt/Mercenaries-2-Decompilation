# Animation graph nodes, rows and samplers (0x82800000-0x8280FFFF)

The rest of the animation graph block, mapped 2026-12-05: every function
in 0x82800000-0x8280FFFF now has a name. [animation-graph.md](animation-graph.md)
covers the driver and the node kinds; [locomotion-node-gait-pick.md](locomotion-node-gait-pick.md)
the gait pick. This page lists the node classes' methods, the animation
table rows and their getters and setters, the row cache, samplers and the
locomotion node's weight easing.

Provenance: **from the 360 code**. Each name was given in the main Ghidra
project (tag `map5`, 2026-12-05) after reading the function's callers,
callees, strings and constants. Names describe what the code does; where
a role is a best reading rather than certain, the note says so. Nothing
here is decompiler output.

**What the port needs from here**

- The locomotion node eases its nine blend weights toward 0 at a rate of
  0.3 a step (0x82809010, 0x82809A50, 0x8280ACB8), the strafe pair at 0.2
  (0x8280B4A0, 0x8280B6A0), and moves its clip-length term at 0.7
  (0x8280B5A8). The port's `m2-engine` `blend.rs` uses its own rates.
- Animation table rows are resolved through a 64-entry most-recently-used
  cache keyed on columns 1 to 4 (0x8280B7D8, hash 0x8280BE90). It is a
  speed measure only; the port can look rows up directly.
- Vehicle riders take their row from the seat's `VehicleAnimationSet`
  (0x82801090), people from `HumanAnimationSet` plus the equipped weapon
  (0x828011C0).

## Nodes, rows, samplers and the row cache

| Address | Name | What it does |
|---|---|---|
| 0x828001F8 | `AnimNodeA_Dtor` | destructor of an animation node (vtable 0x8206ECF0): releases six clip handles at +0x2C..+0x3C |
| 0x828002C8 | `AnimNode_ForwardToChild` | calls child +0x28 slot (0x827FC4F8) then passes the argument on (0x827FC358) |
| 0x82800308 | `AnimNodeA_Update` | node update (vtable 0x8206ECF0): reads the owner's grapple partner (HumanPhys_GrappleOf), clamps and blends; called through the vtable only |
| 0x82800850 | `AnimNodeA_DeletingDtor` | deleting destructor of 0x828001F8 |
| 0x82800898 | `AnimNodeA_CopyXformAt34` | copies a transform from arg+0x34 (helper of 0x82800308) |
| 0x828008D0 | `AnimNodeA_CopyXformAt54` | copies a transform from arg+0x54 (helper of 0x82800308) |
| 0x82800908 | `AnimNodeA_BindSkeleton` | binds the node to a skeleton: per bone maps 0x82826D78 tracks |
| 0x82800D10 | `AnimNodeB_Dtor` | destructor (vtable 0x8206F030), releases clip handles +0x34, +0x28 |
| 0x82800DB8 | `AnimNodeB_SetWeight` | forwards a weight to the child at +0x34 (slot 9), mode 1 or 3 by flag +0x30 |
| 0x82800E38 | `AnimNode_Return0` | returns 0 (43 vtable slots) |
| 0x82800E58 | `AnimNodeB_IsDone` | true when not paused (+0x30) and child slot 10 reports done |
| 0x82800EE0 | `AnimNodeB_CanBlendOut` | true when not paused and child slot 11(t) answers true |
| 0x82800F70 | `AnimNodeB_DeletingDtor` | deleting destructor of 0x82800D10 |
| 0x82800FB8 | `AnimBlend_PickCurveValue` | picks a value between two floats by a 5,2,7,1,.. order table (blend curve kind) |
| 0x82801090 | `AnimSet_BuildVehicleRiderRow` | vehicle rider animation set (0x182624E1): finds the rider's seat via RiderLink/SeatLink and the vehicle's VehicleAnimationSet, fills the row |
| 0x828011C0 | `AnimSet_BuildHumanRow` | human animation set (0xE00B080C): fills a row from HumanAnimationSet and the equipped weapon (Equipment) |
| 0x82801378 | `AnimSet_PickRowDefaults` | writes default row (hash 0x9D886544, -1, -1) then looks a row up in column 6 |
| 0x82801970 | `AnimSamplerDriveBy_Init` | drive-by sampler init (vtable 0x8206F380), used by AnimDriveBy_Create |
| 0x82801AE0 | `AnimSampler_SetPlaybackRate` | sets the sampler's rate from the row (0x82801650) and pushes it through slots 0x60.. |
| 0x82801B78 | `AnimSampler_SetClipAndReset` | sets a clip, clears the handle and re-reads its length |
| 0x82801C08 | `AnimSampler_SetRateAndReset` | sets the rate (0x82801AE0), clears the handle |
| 0x82801C90 | `AnimSampler_Restart` | resets the sampler, stores the clip at +0x44 and sets the rate (43 refs) |
| 0x82801DC8 | `AnimSampler_StepForward` | forwards a time step to 0x8280F7D8 |
| 0x82801DF8 | `AnimRow_SetCol1` | animation table row: set column 1 |
| 0x82801E40 | `AnimRow_SetCol2` | animation table row: set column 2 |
| 0x82801E88 | `AnimRow_SetCol3` | animation table row: set column 3 |
| 0x82801ED0 | `AnimRow_Assign` | assigns a row (copy) |
| 0x82801F08 | `AnimRow_CopyFrom` | frees then copies an owned array row |
| 0x82801F60 | `AnimRowH_SetCol1` | human row: set column 1 |
| 0x82801FA8 | `AnimRowH_SetCol2` | human row: set column 2 |
| 0x82801FF0 | `AnimRowH_SetCol3` | human row: set column 3 |
| 0x82802038 | `AnimRowH_SetCol4` | human row: set column 4 |
| 0x82802080 | `AnimRowH_SetCol5` | human row: set column 5 |
| 0x828020C8 | `AnimRowH_SetCol6` | human row: set column 6 |
| 0x82802110 | `AnimRowH_Assign` | assigns a human row |
| 0x82802148 | `AnimRow_GetCol1` | row column 1 (owned pointer) |
| 0x82802180 | `AnimRow_GetCol2` | row column 2 (owned pointer) |
| 0x828021B8 | `AnimRow_GetCol6` | row column 6 (owned pointer) |
| 0x828021F0 | `AnimRow_GetCol7Float` | row column 7 (float) |
| 0x82802228 | `AnimRow_GetCol8Float` | row column 8 (float) |
| 0x82802260 | `AnimRow_SetCol0` | row column 0 set |
| 0x828022A8 | `AnimRow_GetCol2B` | row column 2 (owned pointer), 8 callers |
| 0x828022E0 | `AnimRow_GetCol7Handle` | row column 7 (handle deref) |
| 0x82802318 | `AnimRow_GetCol7Entry` | row column 7 data entry i |
| 0x82802360 | `AnimRow_GetCol8FloatB` | row column 8 (float) |
| 0x82802398 | `AnimRow_GetCol9Float` | row column 9 (float) |
| 0x828023D0 | `AnimRow_SetCol0B` | row column 0 set |
| 0x82802418 | `AnimRow_ClearA` | clears a row handle slot |
| 0x82802448 | `AnimRow_FreeA` | frees a row's owned array |
| 0x82802470 | `AnimRow_ClearB` | clears a row handle slot |
| 0x828024A0 | `AnimRow_FreeB` | frees a row's owned array |
| 0x828024D8 | `AnimSampler_DeletingDtor` | deleting destructor of the sampler (0x82802520) |
| 0x82802520 | `AnimSampler_Destruct` | sampler destructor (130 refs, member of every graph) |
| 0x82802548 | `AnimSet_RowsPtr` | animation set + 0x2C (rows) |
| 0x82802558 | `AnimTable_FindRowCol6` | finds a row by column 6 |
| 0x82802590 | `AnimTable_FindRowCol7` | finds a row by column 7 |
| 0x828025F0 | `AnimNodeIK_Solve` | the root-offset post node's evaluate (vtable 0x8206F6B8, kind 10): turns the root bone (+0x28) by a yaw about Y (+0x2C) and a roll about Z (+0x30), lifted by +0x34 on Y, after the blend. See the note below |
| 0x82802888 | `AnimNodeLook_Init` | root-offset node init (misnamed "look"): finds the skeleton root 0xCBC1EB51 on the owner (0x82429658), zeroes the yaw, roll and lift |
| 0x82802950 | `AnimNodeLook_Destruct` | root-offset node destructor (vtable 0x8206F6B8) |
| 0x828029D8 | `Xform_BuildFromParts` | builds a 3x4 transform from two vec4s and a scale |
| 0x82802A40 | `AnimNodeLook_DeletingDtor` | deleting destructor of 0x82802950 |
| 0x82802AA8 | `AnimGraph_RootEvaluate` | evaluates the root pose (+0x1534) and stores it |
| 0x82805EA8 | `AnimGraphPerson_Destruct` | destructor of the per-person graph (vtable 0x82070228): destroys every member sampler and node |
| 0x82806BC0 | `AnimGraphPerson_OnMessage` | on message 0x238009A9 resets via 0x82806B48, then forwards to the root |
| 0x82806C20 | `AnimGraphPerson_UpdateAimBlend` | blends aim when state +0x30 is 2, reading two child weights |
| 0x82806FB0 | `AnimGraph_DebugDumpNodeA` | graph dump to the debug graph text (only once, flag bit 3) |
| 0x82809010 | `LocoNode_DecayWeightsA` | eases nine locomotion blend weights toward 0 at rate 0.3 |
| 0x82809A50 | `LocoNode_DecayWeightsB` | eases weights at 0.3 and negates a direction |
| 0x8280ACB8 | `LocoNode_DecayWeightsC` | eases weights at 0.3 and sets a direction |
| 0x8280B4A0 | `LocoNode_DecayWeightsStrafe` | eases +0x11A8, +0x11B0 at 0.2 and reads the person's component 0x836572EC |
| 0x8280B5A8 | `LocoNode_ScaleByClipLength` | moves +0x119C toward a value at 0.7 using the clip's duration, clamped |
| 0x8280B6A0 | `LocoNode_DecayWeightsD` | eases +0x11AC, +0x11B0 at 0.2 |
| 0x8280B7D8 | `AnimRowCache_Lookup` | looks a (row, key) up in a 64-entry most-recently-used cache, building it if missing |
| 0x8280B8E8 | `AnimRowCache_Init` | links the 63 cache slots (0x168 bytes each at 0x82E6EE30) |
| 0x8280BD68 | `AnimRowCache_Build` | builds a cache entry from a human row |
| 0x8280BE90 | `AnimRowCache_Hash` | hash of a row's columns 1, 2, 3, 4 |
| 0x8280BEF8 | `AnimRowCache_TakeOldest` | takes the least recently used entry |
| 0x8280BFB8 | `AnimRowCache_Touch` | moves an entry to the front |
| 0x8280C060 | `AnimRowCache_PrimeHuman` | walks the human animation set (0xE00B080C) and fills the cache |
| 0x8280C238 | `LocoNode_SetF2C` | sets float +0x2C |
| 0x8280C250 | `LocoNode_SetF30` | sets float +0x30 |
| 0x8280C2F8 | `AnimRow_GetCol1B` | row column 1 |
| 0x8280C330 | `AnimRow_GetCol3` | row column 3 |
| 0x8280C368 | `AnimRow_GetCol4` | row column 4 |
| 0x8280C3A0 | `AnimMap128_Find` | 128-slot hash map find |
| 0x8280C420 | `AnimMap128_Set` | 128-slot hash map set |
| 0x8280C490 | `AnimMap128_Remove` | 128-slot hash map remove wrapper |
| 0x8280C4C8 | `AnimMap128_AddIfMissing` | adds a key when absent |
| 0x8280C548 | `AnimMap128_RemoveKey` | removes a key |
| 0x8280C6D0 | `AnimMap128_Init` | clears the map |
| 0x8280C718 | `AnimMap128_ClearHeader` | clears 4 bytes at +4 |
| 0x8280C770 | `AnimGraph_RootEvaluateB` | evaluates the pose at +0x2CC and stores it |
| 0x8280D0F8 | `AnimGraphRider_Destruct` | destructor of the rider graph (vtable 0x82070708) |
| 0x8280D318 | `LocoNode_TurnToward` | turn helper: moves an angle toward a target with sign, abs and smoothstep |
| 0x8280D5C8 | `AnimGraph_DebugDumpNodeB` | graph dump (flag bit 3) |
| 0x8280D6E8 | `AnimGraphRider_Update` | rider graph update: reads the rider's seat record (0x836572EC), the vehicle's motion and picks blends |
| 0x8280DBE0 | `AnimGraphRider_PickByXZSpeed` | picks a clip by the vehicle's level speed |
| 0x8280DD68 | `AnimGraphRider_PickBySpeed` | picks a clip by the vehicle's 3D speed and its duration |
| 0x8280E250 | `AnimGraphRider_DecayWeights` | eases weights at 0.3 |
| 0x8280E2B0 | `AnimGraphRider_DecayWeight1F8` | eases +0x1F8 at 0.3 |
| 0x8280E2E8 | `AnimGraphRider_SetChildWeight` | sets weight on the child at +0x128 (mode 3) |
| 0x8280E348 | `AnimGraphRider_SetDirection` | eases +0x1F8 and sets a direction vector |
| 0x8280E470 | `AnimNodeC_Dtor` | destructor (vtable 0x82070A18) freeing its pose buffer |
| 0x8280E518 | `AnimNode_ResetPose` | resets the pose (0x827FC150) |
| 0x8280E548 | `AnimRagdoll_BuildBonePose` | builds bone transforms from the pose to world, by skeleton parents (ragdoll start) |
| 0x8280E858 | `AnimNode_CopyPoseOut` | copies a pose to +0x28 |
| 0x8280E9C0 | `AnimGraphLoco_Update` | locomotion graph step: LocoNode_Step then aim blend (0x82806C20) |
| 0x8280EA50 | `AnimGraphLoco_ReadSeatDirection` | reads the person's seat record and sets a direction |
| 0x8280EC18 | `AnimGraphPerson_DestructThunk` | calls 0x82805EA8 |
| 0x8280EC40 | `AnimGraphLoco_SetF70` | sets +0x70 |
| 0x8280EC58 | `AnimGraphLoco_Owner` | returns +0x2C |
| 0x8280ED58 | `AnimGraphPerson_DestructThunkB` | calls 0x82805EA8 |
| 0x8280EDA8 | `AnimPose_RemapTracks` | maps a clip's tracks onto a skeleton's bones by name |
| 0x8280F260 | `AnimSampler_Clip` | returns the sampler's clip (+0x28), 69 refs |
| 0x8280F358 | `AnimSampler_Duration` | clip length x rate (+0x38) |
| 0x8280F650 | `AnimSampler_ScaledTime` | clip time +0x4C x scale +0x34 |
| 0x8280F688 | `AnimSampler_DebugText` | "Animation Sampler anim=%s tsize=%d" debug text |
| 0x8280F718 | `AnimSamplerBase_Destruct` | destructor (vtable 0x820712D0): unregisters the clip and frees the track map |
| 0x8280F7E8 | `AnimSampler_SetClipResource` | swaps the clip resource (release old, request new, remap tracks) |
| 0x8280F878 | `AnimSampler_RequestClip` | asks the resource manager for the clip (level 3) |
| 0x8280F8B8 | `AnimSampler_ReleaseClip` | releases the clip at the resource manager |
| 0x8280F8F8 | `AnimSampler_BuildTrackMap` | builds the bone index list from the skeleton's bone names |
| 0x8280FA50 | `AnimSampler_SetLoopFlags` | sets loop bit and forwards to the clip player |
| 0x8280FBA8 | `AnimClip_TimeF4C` | returns float +0x4C |
| 0x8280FE88 | `AnimNodeD_Destruct` | destructor (vtable 0x82071638) |
| 0x8280FF48 | `Xform_ApplyToPose` | applies a transform to a pose (0x82193548, 0x82193E78) |

### The root-offset node (`AnimNodeLook_*`)

No head look, despite the name: bone 0xCBC1EB51 is the skeleton's root
(`partition.rs`). Each graph's post node turns the root after the blend.
From the 360 code (traced 2026-12-10):

- **Yaw (+0x2C):** `LocoNode_SetF2C` 0x8280C238, called once from
  `LocoNode_Step` 0x82807EC8, with the feet's offset from the body
  (+0x1580) plus the node's heading less the entity's
  (0x82855A28). So the model faces its feet's heading. The port does
  this by drawing people at their feet's heading (`Npc::feet`, the
  player's `facing`).
- **Roll (+0x30):** `LocoNode_SetF30` 0x8280C250, the run lean
  (`LocoNode_UpdateLean` 0x82806D00 for the shared node, and
  `LocoNode_TurnToward` 0x8280D318 for the civilians' loose movement
  node). Ported in #1176/#1182.
- **Lift (+0x34):** stored only by the inits (0x82802780, 0x82802888),
  so it is always 0.

Nothing more to port.

## Generated helpers (destructors, unwind funclets, empty slots)

Small functions named by pattern: deleting destructors (by their vtable), exception-unwind funclets (by their parent) and empty or return-0 slots.

| Address | Name | What it does |
|---|---|---|
| 0x82800088 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x828000B0 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x74 |
| 0x828000D8 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x6c |
| 0x82800100 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -100 |
| 0x82800128 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x5c |
| 0x82800150 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x54 |
| 0x82800178 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x4c |
| 0x828001A0 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x44 |
| 0x828001C8 | `Unwind_AnimGroundWater_Create` | EH unwind funclet of 0x827FFA70: calls Mem_FreeThunkB on the frame slot -0x3c |
| 0x8280029C | `Unwind_F828001F8` | EH unwind funclet of 0x828001F8: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x82800C64 | `Unwind_AnimSpecialUpper_Create` | EH unwind funclet of 0x82800A38: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x82800C8C | `Unwind_AnimSpecialUpper_Create` | EH unwind funclet of 0x82800A38: calls Mem_FreeThunkB on the frame slot -0x40 |
| 0x82800CB4 | `Unwind_AnimSpecialUpper_Create` | EH unwind funclet of 0x82800A38: calls Mem_FreeThunkB on the frame slot -0x38 |
| 0x82800CDC | `Unwind_AnimSpecialUpper_Create` | EH unwind funclet of 0x82800A38: calls Mem_FreeThunkB on the frame slot -0x30 |
| 0x82800D8C | `Unwind_F82800D10` | EH unwind funclet of 0x82800D10: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x82801854 | `Unwind_AnimSampler_PickClip` | EH unwind funclet of 0x82801730: calls 0x82802448 on the frame slot -0x38 |
| 0x8280187C | `Unwind_AnimSampler_PickClip` | EH unwind funclet of 0x82801730: calls 0x828024A0 on the frame slot -0x28 |
| 0x82801940 | `Unwind_AnimSampler_Create` | EH unwind funclet of 0x828018B0: calls 0x8280F718 on the frame slot 0x14 |
| 0x82801A04 | `Unwind_F82801970` | EH unwind funclet of 0x82801970: calls 0x8280F718 on the frame slot 0x14 |
| 0x82802830 | `Unwind_AnimPost_Create` | EH unwind funclet of 0x82802780: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x82802858 | `Unwind_AnimPost_Create` | EH unwind funclet of 0x82802780: calls 0x827FC050 on the frame slot 0x14 |
| 0x828029A0 | `Unwind_F82802950` | EH unwind funclet of 0x82802950: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x82804120 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x82804148 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804174 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828041A0 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828041CC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828041F8 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804224 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804250 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280427C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828042A8 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828042D4 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x82804300 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280432C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804358 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804384 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828043B0 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828043DC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804408 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804434 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804460 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280448C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828044B8 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828044E4 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804510 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280453C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804568 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804594 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828045C0 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828045EC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x82804618 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804644 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804670 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280469C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828046C8 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828046F4 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804720 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280474C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804778 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828047A4 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828047D0 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x828047FC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804828 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804854 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804880 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828048AC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828048D8 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x8280FE88 on the frame slot 0x14 |
| 0x82804904 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x82804930 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x8280495C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802520 on the frame slot 0x14 |
| 0x82804988 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x8280FE88 on the frame slot 0x14 |
| 0x828049B4 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x828049E0 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x82804A0C | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82811250 on the frame slot 0x14 |
| 0x82804A38 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FB050 on the frame slot 0x14 |
| 0x82804A64 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82802950 on the frame slot 0x14 |
| 0x82804A90 | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x82811FA0 on the frame slot 0x14 |
| 0x82804ABC | `Unwind_F82802B10` | EH unwind funclet of 0x82802B10: calls 0x827FCF78 on the frame slot 0x14 |
| 0x8280618C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x828061B4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828061E0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280620C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806238 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806264 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806290 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828062BC | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828062E8 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806314 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806340 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x8280636C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806398 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828063C4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828063F0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280641C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806448 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806474 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828064A0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828064CC | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828064F8 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806524 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806550 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280657C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828065A8 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828065D4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806600 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280662C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806658 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806684 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828066B0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828066DC | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806708 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806734 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806760 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280678C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828067B8 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828067E4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806810 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x8280683C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806868 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x82806894 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828068C0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828068EC | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806918 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806944 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x8280FE88 on the frame slot 0x14 |
| 0x82806970 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x8280699C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828069C8 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802520 on the frame slot 0x14 |
| 0x828069F4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x8280FE88 on the frame slot 0x14 |
| 0x82806A20 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806A4C | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806A78 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82811250 on the frame slot 0x14 |
| 0x82806AA4 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x827FB050 on the frame slot 0x14 |
| 0x82806AD0 | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82802950 on the frame slot 0x14 |
| 0x82806AFC | `Unwind_F82805EA8` | EH unwind funclet of 0x82805EA8: calls 0x82811FA0 on the frame slot 0x14 |
| 0x8280B8C0 | `Unwind_F8280B7D8` | EH unwind funclet of 0x8280B7D8: calls 0x828024A0 on the frame slot -0x28 |
| 0x8280C1F0 | `DeletingDtor_8280C1F0` | deleting destructor: runs 0x82805EA8 then frees |
| 0x8280C6C8 | `Stub_Empty_8280C6C8` | empty |
| 0x8280CB20 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x8280CB48 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280CB74 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280CBA0 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280CBCC | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280CBF8 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x827FB050 on the frame slot 0x14 |
| 0x8280CC24 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82802950 on the frame slot 0x14 |
| 0x8280CC50 | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x82811FA0 on the frame slot 0x14 |
| 0x8280CC7C | `Unwind_AnimLooseMovement_Create` | EH unwind funclet of 0x8280C7D8: calls 0x827FCF78 on the frame slot 0x14 |
| 0x8280D0C8 | `Unwind_F8280CCB0` | EH unwind funclet of 0x8280CCB0: calls 0x828024A0 on the frame slot -0x80 |
| 0x8280D19C | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x827FDAB0 on the frame slot 0x14 |
| 0x8280D1C4 | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280D1F0 | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280D21C | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280D248 | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82802520 on the frame slot 0x14 |
| 0x8280D274 | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x827FB050 on the frame slot 0x14 |
| 0x8280D2A0 | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82802950 on the frame slot 0x14 |
| 0x8280D2CC | `Unwind_F8280D0F8` | EH unwind funclet of 0x8280D0F8: calls 0x82811FA0 on the frame slot 0x14 |
| 0x8280E3C0 | `DeletingDtor_8280E3C0` | deleting destructor: runs 0x8280D0F8 then frees |
| 0x8280E4EC | `Unwind_F8280E470` | EH unwind funclet of 0x8280E470: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x8280E7F0 | `Unwind_F8280E548` | EH unwind funclet of 0x8280E548: calls FxAlloc_Free on the frame slot -0x24 |
| 0x8280E8D8 | `Stub_Empty_8280E8D8` | empty |
| 0x8280E8E8 | `DeletingDtor_8280E8E8` | deleting destructor: runs 0x8280E470 then frees |
| 0x8280EBD0 | `DeletingDtor_8280EBD0` | deleting destructor: runs 0x8280EC18 then frees |
| 0x8280ED10 | `DeletingDtor_8280ED10` | deleting destructor: runs 0x8280ED58 then frees |
| 0x8280F07C | `Unwind_F8280EDA8` | EH unwind funclet of 0x8280EDA8: calls HkArray_PopA on the frame slot -0x50 |
| 0x8280F0A4 | `Unwind_F8280EDA8` | EH unwind funclet of 0x8280EDA8: calls HkArray_PopB on the frame slot -0x40 |
| 0x8280F1E4 | `Unwind_AnimSamplerBase_Init` | EH unwind funclet of 0x8280F0E8: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x8280F7AC | `Unwind_F8280F718` | EH unwind funclet of 0x8280F718: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x8280F7D8 | `Stub_Empty_8280F7D8` | empty |
| 0x8280FB60 | `DeletingDtor_8280FB60` | deleting destructor: runs 0x8280F718 then frees |
| 0x8280FDBC | `Unwind_AnimPair_Create` | EH unwind funclet of 0x8280FD50: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x8280FDE4 | `Unwind_AnimPair_Create` | EH unwind funclet of 0x8280FD50: calls 0x827FC050 on the frame slot 0x14 |
| 0x8280FEE4 | `Unwind_F8280FE88` | EH unwind funclet of 0x8280FE88: calls 0x827FB7D8 on the frame slot 0x14 |
| 0x8280FF0C | `Unwind_F8280FE88` | EH unwind funclet of 0x8280FE88: calls 0x827FC050 on the frame slot 0x14 |
| 0x8280FF98 | `DeletingDtor_8280FF98` | deleting destructor: runs 0x8280FE88 then frees |
