# Last gameplay and engine functions, and generated helper names

Mapped 2026-12-05. The few functions left in the gameplay and engine
ranges after rounds 1-84 (physics, trees, water, the zlib-backed
decompression streams, resource handler destructors, component store
inserts and more), and the small functions named by pattern across the
same ranges: deleting destructors named by their vtable, exception-unwind
funclets named by the function they belong to (`Unwind_<parent>`), and
empty or return-0 virtual slots, each marked as such in the table.

Provenance: **from the 360 code**. Each name was given in the main Ghidra
project (tag `map5`, 2026-12-05) after reading the function's callers,
callees, strings and constants. Names describe what the code does; where
a role is a best reading rather than certain, the note says so. Nothing
here is decompiler output.

## Last functions in the gameplay and engine ranges

| Address | Name | What it does |
|---|---|---|
| 0x8215BEF0 | `PhysShapeA_DeletingDtor` | deleting destructor, vtable 0x820C79A8 |
| 0x82168760 | `AllocatorB_DeletingDtor` | deleting destructor, vtable 0x8200A678; frees through the pool allocator 0x825D8850 (tag 0x27) |
| 0x82171228 | `Obj820C7D90_DeletingDtor` | deleting destructor, vtable 0x820C7D90 |
| 0x8217DB70 | `Listener_ForwardIfSet` | if event+8 set: calls slot 2 then slot 1(event) on the listener |
| 0x82181788 | `PhysActor_ApplyImpulseScaled` | scales a vec3 by global 0x83133EF0 and hands it to the body index's impulse (0x8216DDE0) |
| 0x8218B4F0 | `PhysDamage_SpawnEffectTemplate` | builds a transform, spawns a template (Template_Spawn) and posts a damage event |
| 0x8218F178 | `PhysActor_ApplyImpulseX10` | vec3 x10.0 then 0x8216DCC8 on body index (Havok units) |
| 0x82198E80 | `PhysAction820C93E8_DeletingDtor` | deleting destructor for a Havok action (vtables 0x820C93E8/0x820C93FC) |
| 0x8219D0B8 | `PhysVmx_BatchStep8219D0B8` | the car step's extra part with a player's character aboard: damping, low-speed steering boost, extra gravity (the count at +0x208 is the car's wheels); corrected 2026-12-26, see [gaps/player-aboard-steering.md](gaps/player-aboard-steering.md) |
| 0x821A9BA0 | `Obj820C96C8_DeletingDtor` | deleting destructor, vtable 0x820C96C8 |
| 0x821AD720 | `Ptr_Plus4` | returns p+4 (locomotion node helper) |
| 0x821ADD88 | `Trees_FreeAllSets` | frees the 0x550-byte tree set array at 0x83133E9C |
| 0x821AF100 | `Polyline_SegmentDistance` | distance from a 2D point to segment i of a closed polyline (for Tracked_NearestDistance) |
| 0x821B3C38 | `Profile_LookupSlotValue` | binary search of a hash table (0x82855778); default at +0x30 |
| 0x821B4658 | `Array_InitClear` | array header init and zero-fill (resource handler load) |
| 0x821C2550 | `SortedU32Pairs_Find` | binary search on 8-byte (key,value) pairs by key |
| 0x821D1FA0 | `Water_EdgeLerpAtY` | interpolates a point on edge p4-p5 at height y (water patch clipping) |
| 0x821E02B8 | `EffectSlots_Reset` | resets six effect slot records (value 0x820BAF14, -1 handles) |
| 0x821F2590 | `Trees_CellVmx` | tree cell VMX bounds math; decompile truncated by VMX128 |
| 0x821F3588 | `Debug_AddPrimBox` | queues a primitive (box) into the debug draw list |
| 0x821F73D0 | `FxChunk_ReadEntries` | reads chunk entries for the FX system reader |
| 0x821FCB68 | `Model_BuildIndexBufferCopy` | finds a model (kind 0x5B724250) and copies its index buffer |
| 0x8220BBC8 | `ZStream_AllocPools` | allocates the six 0x18050-byte decompression stream records |
| 0x8220BCF8 | `ZStream_RegisterTasks` | registers the three decompression job callbacks (hashes 0xA4EA1A93, 0xC91F0739, 0x6717B12E) |
| 0x8220BDA8 | `ZStream_FreePools` | frees the six stream records (inflateEnd 0x82814110) |
| 0x8220BDF8 | `ZStream_PumpSlot` | pumps one decompression slot per frame |
| 0x8220BEA0 | `ZStream_OpenSegs` | opens a 'segs' compressed block header |
| 0x8220BFF0 | `ZStream_InflateStep` | one inflate step with the output window |
| 0x8220C080 | `ZStream_WriteOut` | writes inflated output to a GPU buffer |
| 0x8220C240 | `ZStream_Init` | inflateInit2 with version "1.2.3" |
| 0x8220C2B8 | `ZStream_JobRun` | decompression job body |
| 0x8220C598 | `ZStream_FrameUpdate` | frame update of the decompression streams (Game_FrameUpdate) |
| 0x822147E8 | `EventHandler820D1AF0_DeletingDtor` | deleting destructor |
| 0x82214858 | `Obj820C96C8_DeletingDtorB` | deleting destructor, vtable 0x820C96C8 |
| 0x82226258 | `EventQueue_PushHandler` | appends a handler to the 0x12200C list (count +0x127010, cap +0x127014) |
| 0x822F5D50 | `Stimulus_FreeSlot` | clears a slot in the 1300-entry stimulus table 0x8364DE90 |
| 0x822FB8C0 | `AnimNode_InitBase` | animation node base init (0x82855C60) |
| 0x82300978 | `AiDebug_FormatBlockedA` | " blk %.1f" text for the AI debug view (+0x70) |
| 0x82300C58 | `AiDebug_FormatBlockedB` | " blk %.1f" text for the AI debug view (+0x84) |
| 0x82300F40 | `AiState_DeletingDtor` | deleting destructor of an AI state |
| 0x82364118 | `SoundHandle_StopA` | stops a queued Pal sound (PalQueue_PushRemove) under the sound lock |
| 0x82364370 | `SoundHandle_StopB` | stops a queued Pal sound (same body as 0x82364118) |
| 0x82365E78 | `ScriptSound_FireCallback` | calls a script's sound callback and clears the slot |
| 0x823660F0 | `SoundHandle_StopC` | stops a queued Pal sound (same body as 0x82364118) |
| 0x82366728 | `SoundInstance_TogglePause` | toggles pause on a Pal instance by id |
| 0x823D9310 | `CompStore_Explosive_Insert` | record store insert for Explosive |
| 0x823D9420 | `CompStore_WeaponEffects_Insert` | record store insert for WeaponEffects |
| 0x823D9498 | `CompStore_WeaponScatter_Insert` | record store insert for WeaponScatter |
| 0x823F9BC0 | `ResHandler_DeletingDtor_823F9BC0` | resource handler deleting destructor (vtable 0x820C9954) |
| 0x823FA710 | `ResHandler_DeletingDtor_823FA710` | resource handler deleting destructor |
| 0x823FA848 | `ResHandler_DeletingDtor_823FA848` | resource handler deleting destructor |
| 0x823FC388 | `ResHandler_DeletingDtor_823FC388` | resource handler deleting destructor |
| 0x823FC558 | `ResHandler_DeletingDtor_823FC558` | resource handler deleting destructor |
| 0x823FD2E0 | `ResHandler_DeletingDtor_823FD2E0` | resource handler deleting destructor |
| 0x823FE6A0 | `ResHandler_DeletingDtor_823FE6A0` | resource handler deleting destructor |
| 0x823FEEF8 | `ResHandler_DeletingDtor_823FEEF8` | resource handler deleting destructor |
| 0x823FF4B8 | `ResHandler_DeletingDtor_823FF4B8` | resource handler deleting destructor |
| 0x823FF958 | `ResHandler_DeletingDtor_823FF958` | resource handler deleting destructor |
| 0x823FFA78 | `ResHandler_DeletingDtor_823FFA78` | resource handler deleting destructor |
| 0x823FFD48 | `ResHandler_DeletingDtor_823FFD48` | resource handler deleting destructor |
| 0x823FFF30 | `ResHandler_DeletingDtor_823FFF30` | resource handler deleting destructor |
| 0x824000D0 | `ResHandler_DeletingDtor_824000D0` | resource handler deleting destructor |
| 0x824005B8 | `ResHandler_DeletingDtor_824005B8` | resource handler deleting destructor |
| 0x82401730 | `ResHandler_DeletingDtor_82401730` | resource handler deleting destructor |
| 0x824018B8 | `ResHandler_DeletingDtor_824018B8` | resource handler deleting destructor |
| 0x82401D18 | `ResHandler_DeletingDtor_82401D18` | resource handler deleting destructor |
| 0x82402E88 | `ResHandler_DeletingDtor_82402E88` | resource handler deleting destructor |
| 0x82403208 | `ResHandler_DeletingDtor_82403208` | resource handler deleting destructor |
| 0x824032F0 | `ResHandler_DeletingDtor_824032F0` | resource handler deleting destructor |
| 0x82404200 | `ResHandler_DeletingDtor_82404200` | resource handler deleting destructor |
| 0x82404490 | `ResHandler_DeletingDtor_82404490` | resource handler deleting destructor |
| 0x824045B8 | `ResHandler_DeletingDtor_824045B8` | resource handler deleting destructor |
| 0x824046D0 | `ResHandler_DeletingDtor_824046D0` | resource handler deleting destructor |
| 0x824054E0 | `ResHandler_DeletingDtor_824054E0` | resource handler deleting destructor |
| 0x824055B0 | `ResHandler_DeletingDtor_824055B0` | resource handler deleting destructor |
| 0x8240DBE0 | `RtObject_VmxPoseUpdate` | VMX transform update for a runtime object; decompile truncated by VMX128 |
| 0x82423C78 | `PtrArray_QuickSortByKey18` | non-recursive quicksort of a pointer array by field +0x18 |
| 0x82443A20 | `PlayerInput_ForwardMasked` | forwards an input record to a handler with bits 0x760 1C0 masked while flag +0x453 is set |
