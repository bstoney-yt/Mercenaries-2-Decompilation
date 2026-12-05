# The Pal sound engine (0x8282DC98-0x82845390)

The 360's own sound engine, "Pal", mapped 2026-12-05: every function from
the music player at 0x8282DC98 to the end of the engine at 0x82845390 now
has a name. [audio.md](audio.md) covers the gameplay side (which sound a
game event plays) and [audio-system.md](audio-system.md) the banks, music
crossfades and the hand-off into Pal. This page is the engine underneath:
pools, categories and fades, instances, waves and voices, the XAudio
layer, the sound database, variations, 3D rolloff and reverb.

Provenance: **from the 360 code**. Each name was given in the main Ghidra
project (tag `map5`, 2026-12-05) after reading the function's callers,
callees, strings and constants. Names describe what the code does; where
a role is a best reading rather than certain, the note says so. Nothing
here is decompiler output.

**What the port needs from here** (the port plays sound through its own
mixer; these are the behaviors to match, not code to translate)

- **Categories**: 15 category records start at volume 1.0 (0x8282FDB8). A
  volume outside 0..1 is clamped to it by `PalCategory_SetVolume`
  (0x8282F578; corrected round 81 from "refused": the decompile sets it
  to 0 or 1); 0x82830C40 and 0x82831E88 were not re-read. The scripts'
  `Sound.SetCategoryVolume` (0x82341198) goes another way, through
  0x8236C678 with a fade time of 0 (not traced further). Fades step per
  frame toward a target (0x82830408).
- **Voices** move through five states: 1 starting, 2 playing, 3 paused,
  4 done, 5 stopped (0x82839D50 and the voice manager around it).
- **Cue variations**: a cue picks its wave at random (0x828429A8), in order
  (0x82842AD8) or shuffled without a repeat (0x82842BA8). Round 81:
  `PalCue_PickVariation` (0x82843000) plays a record whose byte 0x0c is 0
  by its one variant at 0x34, else by the mode byte at 0x2e (0 in order,
  1 random, 2 shuffled, else none) among the 0x2d variants. Shuffled: with
  a last pick and more than one variant, the last's weight is shared
  evenly among the others; else random. The last pick is kept per cue.
  The world's records (`cueorder` example): 344 short, and long ones 23
  in order, 1,123 random, 286 shuffled, each count byte matching the
  variants read. Ported: `m2_engine::audio::KeySounds::pick`.
- **3D**: distance attenuation from the listener uses a rolloff curve
  table (0x82842530, 0x828444B0); the mix runs per active voice against
  the listener (0x82839588). No Doppler step was found.
- **Sound database**: a cue or wave id is found by binary search, or by a
  hash table when the database holds over 1,024 entries (0x82840A38).
- **Pools**: cues, waves and voices come from fixed record pools
  (0x828324B0, 0x828327E8, 0x82832AE8); a voice taken counts against the
  engine's total (+0x14C).

## Music player, categories, fades, banks, pools (0x8282DC98-0x82833FFF)

| Address | Name | What it does |
|---|---|---|
| 0x8282DC98 | `PalStream_StartIfReady` | stream object: if slot 0x30 yields a buffer, submits it (0x82834438) and calls slot 0x2C |
| 0x8282DD08 | `PalStream_QueueFromPool` | takes a free node from the engine's pool (0x828329E0) and queues a stream request (0x828344E0) |
| 0x8282DD58 | `PalStream_OnFinished` | marks the stream done (+0x4C), posts message 0x10 and releases it |
| 0x8282DDB8 | `PalStream_OnFailed` | marks the stream failed (+0x4D), posts message 0x11 and releases it |
| 0x8282DE18 | `PalRing_Pop` | pops one entry from a small ring buffer |
| 0x8282DE98 | `PalStream_StopAll` | under the stream lock, stops every playing stream (used by SoundStreamUi_StopIfPlaying) |
| 0x8282DF78 | `PalStream_PopPending` | under the lock, pops a pending stream request |
| 0x8282E088 | `PalStreamList_Clear` | clears the stream list under its lock |
| 0x8282E108 | `PalStream_FlushFinished` | under the lock, posts finished streams |
| 0x8282E180 | `PalStream_Pump` | under the lock, advances queued streams |
| 0x8282E248 | `PalStreamMgr_Destruct` | stream manager destructor (vtable 0x82075F24) |
| 0x8282E8F0 | `MusicMarkers_ExitAt` | marker table entry p2 of a music track; exit position when p3 is 0 |
| 0x8282E928 | `MusicMarkers_FindByHash` | finds a marker entry by its hash |
| 0x8282F1A0 | `MusicDeck_StaticInit` | one-time init of the two music decks at 0x82E7D610 |
| 0x8282F338 | `PalBank_NameOrDefault` | bank name pointer (+0x10 or +0x50 by flag), else the default |
| 0x8282F370 | `PalBank_AllocHeader` | allocates a bank header from the Pal heap (size by count) |
| 0x8282F460 | `PalWave_StartVoice` | starts a wave on its voice (0x828349C8) |
| 0x8282F488 | `PalEngine_CallSlot0C` | calls slot 3 of the Pal engine object (music deck start) |
| 0x8282F4B8 | `PalWave_StopVoice` | stops a wave's voice (0x828349D0) |
| 0x8282F4E0 | `PalEngine_CallSlot10` | calls slot 4 of the Pal engine object (music deck reset) |
| 0x8282F520 | `PalBanks_FindA` | bank list find (0x82835BF8 at +8) |
| 0x8282F528 | `PalBanks_FindB` | bank list find (0x82835C68 at +8) |
| 0x8282F578 | `PalCategory_SetVolume` | sets a category's volume, refusing values outside 0..1 |
| 0x8282F620 | `PalCueTable_Find` | cue lookup in the global table (+8) |
| 0x8282F730 | `PalWaveBank_ParseHeader` | wave bank header parse: version byte 0x1D, entry size 100 or 0x24 |
| 0x8282F9A8 | `Pal_SetListenerA` | commit: forwards listener data to the engine (0x828349D8) |
| 0x8282F9E0 | `Pal_CommitSlot2C` | commit: engine slot 0x2C |
| 0x8282FA20 | `Pal_CommitSlot30` | commit: engine slot 0x30(arg) |
| 0x8282FA70 | `Pal_CommitSlot34` | commit: engine slot 0x34 |
| 0x8282FAB0 | `PalEngine_LockA` | engine lock helper (0x82832BD0) |
| 0x8282FAC0 | `PalEngine_UnlockA` | engine unlock helper (0x82832D00) |
| 0x8282FCA8 | `PalFade_ReleaseRef` | drops a fade's reference; starts the fade-out when it reaches 0 |
| 0x8282FD28 | `PalFade_UpdateA` | fade step against a bank's current level |
| 0x8282FDB8 | `PalCategories_Init` | inits the 15 category records (volume 1.0, mode 2) |
| 0x8282FE78 | `PalCategories_FindFreeA` | finds a free slot in the first category list (+4) |
| 0x8282FEE8 | `PalCategories_FindFreeB` | finds a free slot in the second category list (+0x2C4) |
| 0x82830408 | `PalFade_Step` | per-frame fade of one category (time, target, rate) |
| 0x82830548 | `PalCategory_ApplyVolumes` | applies a category's volume to its playing waves |
| 0x828305F0 | `PalBankArray_Destroy` | destroys a bank array |
| 0x828306D0 | `PalEngineState_Init` | inits the engine state lists (vtable 0x8282F418) |
| 0x82830768 | `PalEngine_CreateLists` | creates the engine's object lists and pools |
| 0x828308A8 | `PalInstance_FindByWave` | finds the instance that owns a wave |
| 0x82830910 | `PalInstance_FindFirstWave` | finds the first wave of an instance |
| 0x82830978 | `PalInstance_IsIdFree` | true when no instance has this id (+0x134) |
| 0x828309C0 | `PalInstance_FindById` | finds an instance by id |
| 0x82830A18 | `PalInstance_IsPlayingId` | instance by id still playing (0x828366D0) |
| 0x82830A50 | `PalInstance_StopById` | stops instances with an id |
| 0x82830AF0 | `PalInstance_FadeInById` | starts a fade-in on instances with an id |
| 0x82830C40 | `PalCategory_SetVolumeChecked` | category volume set with fade (0..1 only) |
| 0x82830D40 | `PalCategory_FadeA` | starts a fade on the first category list |
| 0x82830DE0 | `PalCategory_ReleaseA` | drops category references (first list) |
| 0x82830E70 | `PalCategory_FadeB` | starts a fade on the second category list |
| 0x82830F10 | `PalCategory_ReleaseB` | drops category references (second list) |
| 0x828310E8 | `PalBank_RemoveCues` | removes a bank's cues and returns their records to the pool |
| 0x82831190 | `PalWaveBank_RemoveWaves` | removes a wave bank's waves and returns records |
| 0x82831238 | `PalBankList_FindById` | finds a bank by id (10 refs) |
| 0x828312E8 | `PalBank_Register` | registers a loaded bank: header, entries, names |
| 0x82831548 | `PalBank_FindForInstance` | finds the bank of an instance's cue |
| 0x828315C0 | `PalBank_FindByCue` | finds the bank that holds a cue |
| 0x82831638 | `PalWaveBank_FindByWave` | finds the wave bank for a wave id |
| 0x82831830 | `PalInstance_AttachToDeck` | attaches an instance to a music deck slot |
| 0x82831918 | `PalInstance_DetachById` | detaches an instance by id |
| 0x82831990 | `PalEngine_FreeAllBanks` | frees every bank and wave bank (Sound_Shutdown) |
| 0x82831E88 | `PalFade_Begin` | starts a 0..1 fade, refusing values outside |
| 0x82832188 | `PalWave_ResolveBankEntry` | resolves a wave's entry in its bank |
| 0x82832210 | `PalEngine_PlayCueOnDeck` | plays a cue and attaches it to a deck |
| 0x82832340 | `PalInstance_ReleaseIfIdle` | releases an instance that has finished (+300 set, count 0) |
| 0x828323B0 | `PalPool_AllocNode` | pool pop (node pool) |
| 0x82832430 | `PalPool_AllocA` | pool pop (+4 pool) |
| 0x828324B0 | `PalPool_AllocCue` | pool pop (cue pool, +0x1C) |
| 0x82832530 | `PalPool_AllocC` | pool pop (+0x34 pool) |
| 0x828325B0 | `PalPool_Free` | pool push (29 refs) |
| 0x82832668 | `PalPool_AllocWave` | pool pop (wave pool, +0x4C) |
| 0x828326E8 | `PalPool_AllocE` | pool pop (+0x64 pool) |
| 0x82832768 | `PalPool_AllocF` | pool pop (+0x94 pool) |
| 0x828327E8 | `PalPool_AllocVoice` | pool pop (voice pool, +0xAC) |
| 0x82832868 | `PalPool_AllocH` | pool pop (+0xC4 pool) |
| 0x828328E8 | `PalEngine_DeletingDtor` | deleting destructor of the Pal engine (0x82837800) |
| 0x82832938 | `PalEngine_AllocA` | alloc from +4 pool |
| 0x82832940 | `PalEngine_FreeA` | free to +4 pool |
| 0x82832958 | `PalEngine_AllocCue` | alloc from cue pool |
| 0x82832960 | `PalEngine_FreeCue` | free to cue pool |
| 0x82832978 | `PalEngine_AllocC` | alloc from +0x34 pool |
| 0x82832980 | `PalEngine_FreeC` | free to +0x34 pool |
| 0x82832998 | `PalEngine_AllocWave` | alloc from wave pool |
| 0x828329A0 | `PalEngine_FreeWave` | free to wave pool |
| 0x828329B8 | `PalEngine_WavePoolHead` | wave pool head (+0x4C) |
| 0x828329C0 | `PalEngine_AllocE` | alloc from +0x64 pool |
| 0x828329C8 | `PalEngine_FreeE` | free to +0x64 pool |
| 0x828329E0 | `PalEngine_AllocNodeLocked` | node alloc under the engine lock (+0x110) |
| 0x82832A40 | `PalEngine_FreeNodeLocked` | node free under the engine lock |
| 0x82832AC8 | `PalEngine_AllocF` | alloc from +0x94 pool |
| 0x82832AD0 | `PalEngine_FreeF` | free to +0x94 pool |
| 0x82832AE8 | `PalEngine_AllocVoice` | takes a voice record, priority -1, counts +0x14C |
| 0x82832B60 | `PalEngine_FreeVoice` | returns a voice record, count -1 |
| 0x82832BB0 | `PalEngine_AllocH` | alloc from +0xC4 pool |
| 0x82832BB8 | `PalEngine_FreeH` | free to +0xC4 pool |
| 0x82832BD0 | `PalEngine_Lock` | enters the engine lock and drains queued commands |
| 0x82832D00 | `PalEngine_Unlock` | applies queued commands and leaves the engine lock |
| 0x82832E08 | `PalPool_CreateA` | creates a pool of n records (Pal heap) |
| 0x82832E98 | `PalPool_CreateB` | creates a pool (Pal heap) |
| 0x82832F28 | `PalPool_CreateC` | creates a pool |
| 0x82832FB8 | `PalPool_CreateD` | creates a pool |
| 0x82833048 | `PalPool_CreateE` | creates a pool |
| 0x828330D8 | `PalPool_CreateF` | creates a pool |
| 0x82833168 | `PalPool_CreateG` | creates a pool |
| 0x828331F8 | `PalPool_CreateH` | creates a pool |
| 0x82833288 | `PalPool_CreateI` | creates a pool |
| 0x82833318 | `PalMixer_Init` | mixer object init (vtables 0x820760B4/0x82076034) |
| 0x828334F8 | `PalMixerB_Init` | second mixer object init (volume 1.0) |
| 0x82833678 | `PalEngine_CreatePools` | creates all record pools and the engine lock |
| 0x828337A8 | `PalEngine_ProcessCommands` | runs the queued command list (1,508 bytes) |
| 0x82833D90 | `PalEngine_Create` | creates the engine: pools, mixers, XAudio voices |

## Commands, instances, waves, voices and the XAudio layer (0x82834000-0x8283BFFF)

| Address | Name | What it does |
|---|---|---|
| 0x828341D8 | `PalCommandList_DeletingDtor` | deleting destructor of the command list (0x828337A8) |
| 0x82834228 | `PalStream_QueueBuffer` | adds a buffer to a stream's 8-entry queue |
| 0x828342E0 | `PalCommand_Init` | command record init (vtable 0x82834270) |
| 0x82834348 | `PalStream_PostMessage` | posts a message to a stream (8-entry queue) and releases the ref (22 refs) |
| 0x82834438 | `PalStream_Submit` | queues buffer 1 and bumps the stream's count |
| 0x828344A0 | `PalStream_Unlink` | unlinks a stream from its list and posts its end |
| 0x828344E0 | `PalStream_InitRequest` | fills a stream request (offset, size, callback) |
| 0x82834578 | `PalHooks_SetAllocA` | sets an allocator hook (0x82B4DD7C) |
| 0x82834588 | `PalHooks_SetFreeA` | sets a free hook (0x82B4DD80) |
| 0x82834598 | `PalHooks_SetAllocB` | sets an allocator hook (0x82B4DD84) |
| 0x828345A8 | `PalHooks_SetFreeB` | sets a free hook (0x82B4DD88) |
| 0x828345B8 | `PalHooks_SetFreeC` | sets a free hook (0x82B4DD8C) |
| 0x828345C8 | `PalHooks_SetAllocC` | sets an allocator hook (0x82B4DD90) |
| 0x82834618 | `PalXenon_InitDevice` | XAudio device init: 0xA0-byte record, master voice (0x8283D088) |
| 0x828347A0 | `PalVoiceTable_Entry` | voice table entry i (0x60-byte rows) |
| 0x82834958 | `PalVoiceTable_NextEntry` | voice table entry i+1 |
| 0x82834970 | `PalVoiceTable_ReleaseAll` | releases every active voice entry |
| 0x828349C8 | `PalXenon_StartHook` | returns +0x1AC (start callback) |
| 0x828349D0 | `PalXenon_StopHook` | returns +0x1A8 (stop callback) |
| 0x828349D8 | `PalXenon_SetListenerById` | finds a listener by id and refreshes it |
| 0x82834A48 | `PalXenon_SetListener3D` | sets a listener's position, velocity and orientation (14 floats) |
| 0x82834BF8 | `PalXenon_SetVtable` | sets vtable 0x82076168 |
| 0x82834C18 | `PalEngine_AllocCLocked` | alloc from +0x34 pool under the lock |
| 0x82834C98 | `PalEngine_FreeCLocked` | free to +0x34 pool under the lock |
| 0x82834E10 | `PalXenon_Create` | creates the XAudio engine singleton (three locks) |
| 0x82834F18 | `PalXenon_UpdateVoices` | updates voices, releases finished ones |
| 0x828351E0 | `PalXenon_UpdateOutput` | per-frame output update (PalEngineXenon_Update) |
| 0x82835358 | `PalXenon_AllocMixBuffer` | allocates the 0xA0 mix buffer (low-level path) |
| 0x82835428 | `PalXenon_ReadDeviceCaps` | reads device capabilities (0x8288B6A0) |
| 0x82835520 | `PalXenon_Suspend` | pauses XAudio processing (+0x208 = 1) |
| 0x82835558 | `PalXenon_Resume` | resumes XAudio processing (+0x208 = 0) |
| 0x82835590 | `PalXenon_Destruct` | destroys the XAudio engine object |
| 0x82835610 | `PalXenon_Start` | starts XAudio: speaker config, master voice, mixer |
| 0x82835770 | `PalXenon_UpdateLocked` | PalXenon_UpdateVoices under the lock |
| 0x82835AC0 | `PalXenon_GetOutputFormat` | reads channel count and sample rate |
| 0x82835BF0 | `PalEngine_GetSingletonTail` | tail of lazy singleton getter (0x82E7D800) |
| 0x82835BF8 | `PalBankTable_FindCue` | cue index to record (16-byte rows) |
| 0x82835C68 | `PalBankTable_FindWave` | wave index to record (8-byte rows) |
| 0x82835CE8 | `PalBankTable_SetWaveVolume` | sets a wave record's volume |
| 0x82835D58 | `PalSoundDb_Free` | frees a sound database's table |
| 0x82835DD0 | `PalObject_DeletingDtor` | deleting destructor (vtable 0x82076030) |
| 0x82836010 | `PalSoundDb_Load` | parses a sound database (PalEngine_AddSoundDb) |
| 0x82836290 | `PalSoundDb_Unload` | removes a sound database (PalEngine_RemoveSoundDb) |
| 0x828363D0 | `PalVolume_Chain` | volume x parent volume |
| 0x82836428 | `PalXenon_SetMagicA` | writes 0x12D687 to the shared word 0x82E7DA38 |
| 0x82836448 | `PalXenon_SetMagicB` | writes 0x12D687 to 0x82E7DA3C |
| 0x82836468 | `PalHooks_SetD` | sets hook 0x82B4DE04 |
| 0x82836478 | `PalHooks_SetE` | sets hook 0x82B4DE08 |
| 0x82836488 | `PalHooks_SetF` | sets hook 0x82B4DE24 |
| 0x82836498 | `PalHooks_SetG` | sets hook 0x82B4DE28 |
| 0x828364A8 | `PalInstance_Release` | releases an instance: waves, voices, pools (flag 0x20 = music) |
| 0x82836550 | `PalInstance_SetPaused` | pause bit 0x80 on the instance and its waves |
| 0x828365D8 | `PalInstance_MarkCuePlayed` | counts the cue as played in its bank row |
| 0x82836660 | `PalInstance_StopWavesOf` | stops an instance's waves of a bank |
| 0x828366D0 | `PalInstance_IsPlaying` | still playing (wave or music path) |
| 0x82836798 | `PalInstance_Position` | play position (wave or music path) |
| 0x828367D0 | `PalInstance_FadeIn` | starts a fade-in (wave or music path) |
| 0x82836898 | `PalInstance_StartOnDeck` | starts the instance's cue on a deck |
| 0x82836A58 | `PalInstance_Stop` | stops an instance unless already stopping (state 2/3) |
| 0x82836B40 | `PalInstance_ApplyVolume` | applies the instance volume to its group |
| 0x82836BD8 | `PalInstance_SetGain` | sets a gain and counts audible instances |
| 0x82837538 | `PalWave_NameOrDefault` | wave name or default |
| 0x82837558 | `PalWave_IsId` | wave id equals |
| 0x82837570 | `PalWave_SetLoop` | sets loop flag and forwards to the voice |
| 0x828377A0 | `PalWave_Position` | voice play position |
| 0x828377D0 | `PalWave_SetPitch` | sets pitch (+0x7C) and forwards |
| 0x82837800 | `PalEngine_Destruct` | engine destructor (vtable 0x8207603C) |
| 0x828393F0 | `PalMixerChannels_Init` | 25 channel slots cleared, count 0xFF |
| 0x82839420 | `PalMixerChannels_Alloc` | allocates n channel records |
| 0x82839490 | `PalMixerChannels_Free` | frees the channel records |
| 0x82839500 | `PalMixerChannels_SetVolume` | sets one channel's volume |
| 0x82839588 | `PalXenon_Mix3D` | 3D mix of the active voices (positions, listener) |
| 0x82839808 | `PalXenon_UpdateStreams` | stream voice update |
| 0x82839B00 | `PalVoiceMgr_Init` | voice manager init (volume 1.0) |
| 0x82839BE0 | `PalVoice_Release` | voice ref drop, returns to +0xC4 pool |
| 0x82839C78 | `PalVoice_Acquire` | voice take from the +0xC4 pool |
| 0x82839D50 | `PalVoice_SetState5` | sets voice state 5 (stopped) |
| 0x82839DD0 | `PalVoice_QueryPosition` | play position by state |
| 0x82839EC8 | `PalStreamVoice_Feed` | feeds the next stream buffer |
| 0x82839FD8 | `PalVoice_CreateSourceVoice` | creates the XAudio source voice for a wave |
| 0x8283A2D0 | `PalVoice_Destroy` | destroys the source voice |
| 0x8283A368 | `PalVoice_Stop` | stops (state 5) and flushes |
| 0x8283A410 | `PalVoice_Start` | starts the source voice when ready |
| 0x8283A538 | `PalVoice_IsAudible` | audible when the category volume is above 0 |
| 0x8283A5B8 | `PalVoice_ReadState` | reads the XAudio voice state |
| 0x8283A6F0 | `PalVoice_FindSlot` | finds a slot index below a threshold |
| 0x8283A768 | `PalVoiceMgr_Destruct` | voice manager destructor |
| 0x8283A7F8 | `PalVoice_LoopStart` | loop start (slot 0x118) |
| 0x8283A868 | `PalVoice_LoopEnd` | loop end or length |
| 0x8283A8C8 | `PalVoice_IsStopped` | state 5 |
| 0x8283A900 | `PalVoice_IsStarting` | state 1 |
| 0x8283A938 | `PalVoice_IsPlaying` | state 2 |
| 0x8283A970 | `PalVoice_IsPausedOrDone` | state 3 or 4 |
| 0x8283A9D8 | `PalVoice_Pause` | state 2 to 3 |
| 0x8283AD08 | `PalVoice_SubmitBuffer` | submits a buffer (0x82843410) |
| 0x8283ADF8 | `PalXenon_UpdateVoice` | per-voice update: volume, pitch, 3D, buffers |
| 0x8283B540 | `PalVoice_OnEnd` | voice end: posts the end to its stream |
| 0x8283B668 | `PalStreamVoice_Update` | stream voice: queue reads, submit buffers |
| 0x8283BC88 | `PalVoiceMgr_Create` | voice manager create (pool and lock) |
| 0x8283BD28 | `PalVoiceMgr_DeletingDtor` | deleting destructor |
| 0x8283BD78 | `PalStreamVoices_UpdateAll` | updates all stream voices under the lock |

## Sources, mix, reverb, voice manager, sound database, variations, rolloff (0x8283C000-0x82845390)

| Address | Name | What it does |
|---|---|---|
| 0x8283C018 | `PalVoice_SetMuted` | sets mute (+0x91) and updates the voice table entry |
| 0x8283C110 | `PalSource_AcquireVoice` | source takes a voice if it has none |
| 0x8283C170 | `PalSource_ReleaseVoice` | source drops its voice |
| 0x8283C1E0 | `PalSource_AttachVoice` | source takes a voice and links a wave to it |
| 0x8283C310 | `PalMixNode_Init` | mixer node init (vtable 0x820768F4, flags 0xC001) |
| 0x8283C3F8 | `PalSources_DropFinished` | drops finished sources |
| 0x8283C4B8 | `PalSources_StealOne` | steals a source for a new wave (PalInstance_StealWave) |
| 0x8283C570 | `PalXenon_SubmitMix` | builds and submits the frame's mix (956 bytes) |
| 0x8283C930 | `PalSources_StopAll` | stops every source |
| 0x8283CA28 | `PalMixNode_Destruct` | mixer node destructor |
| 0x8283CE88 | `PalMixNode_DeletingDtor` | deleting destructor |
| 0x8283CF38 | `PalReverb_DefaultParams` | default reverb parameters (table 0x82B4E090) |
| 0x8283D088 | `PalXenon_MasterSingleton` | master voice singleton |
| 0x8283D198 | `PalReverb_BuildParams` | reverb parameter build (0.67, 0.011, 5000, -1000 ...) |
| 0x8283D428 | `PalXenon_Device` | returns the device singleton 0x82E7DBD8 |
| 0x8283D438 | `PalXenon_ReleaseSubmix` | releases the submix voice (+0x160) |
| 0x8283D510 | `PalXenon_SetEffectParam` | sets an effect parameter on effect slot 0..4 |
| 0x8283D5B8 | `PalXenon_EffectSlot` | effect slot pointer |
| 0x8283D5C8 | `PalXenon_CreateMaster` | creates the mastering voice |
| 0x8283D848 | `PalXenon_DestructDevice` | destroys the device record |
| 0x8283D8C8 | `PalXenon_TryCreateMaster` | true when the mastering voice was made |
| 0x8283D8F8 | `PalXenon_InitDeviceRecord` | device record init (volumes 1.0) |
| 0x8283DA10 | `PalXenon_DeletingDtor` | deleting destructor |
| 0x8283DA78 | `PalFx_SetParamsA` | sets XAudio effect parameters (0x8288F598) |
| 0x8283DB90 | `PalFx_ComputeCoeffs` | filter coefficient from frequency (x 6.545e-5) |
| 0x8283DC90 | `PalFx_ProcessBlock` | effect process block (8-channel) |
| 0x8283DFB0 | `PalFx_SetParamsB` | effect params (100.0 scale) |
| 0x8283E0C8 | `PalFx_Init` | effect init (800.0) |
| 0x8283E168 | `PalFx_Create` | creates an effect (0x144 bytes) |
| 0x8283E1E0 | `PalVoiceMgr_Singleton` | voice manager singleton 0x82E7DBFC |
| 0x8283E1F0 | `PalVoiceMgr_CreateVoice` | creates a source voice for a format |
| 0x8283E410 | `PalVoiceMgr_PopVoice` | pool pop |
| 0x8283E490 | `PalVoiceMgr_PeekVoice` | pool peek |
| 0x8283E4C8 | `PalVoiceMgr_PopB` | pool pop |
| 0x8283E548 | `PalVoiceMgr_PopAt18` | pool pop at +0x18 |
| 0x8283E550 | `PalVoiceMgr_MakeVoice` | makes one XAudio voice |
| 0x8283E670 | `PalXenon_CountChannelsA` | counts output channels (format A) |
| 0x8283E780 | `PalXenon_CountChannelsB` | counts output channels (format B) |
| 0x8283E890 | `PalQueue_Create` | creates a queue (PalQueue.h) |
| 0x8283E920 | `PalQueue_CreateB` | creates a queue |
| 0x8283E9B0 | `PalQueue_CreateC` | creates a queue |
| 0x8283EA40 | `PalVoiceMgr_CreateQueues` | creates the voice manager's queues |
| 0x8283EAB8 | `PalVoiceMgr_Prefill` | makes the initial voices |
| 0x8283EB08 | `PalVoiceMgr_ReturnVoice` | returns a voice to its pool |
| 0x8283F438 | `PalVoiceMgr_AcquireMono` | acquires a voice (format A) |
| 0x8283F620 | `PalVoiceMgr_AcquireStereo` | acquires a voice (format B) |
| 0x8283F7F8 | `PalVoiceMgr_CreateStreamVoice` | creates a stream voice |
| 0x8283FB78 | `PalVoiceMgr_DestroyAll` | destroys every voice |
| 0x82840780 | `PalVoiceMgr_Shutdown` | voice manager shutdown |
| 0x828407E8 | `PalSoundDb_FindCueIndex` | binary search for a cue id |
| 0x82840848 | `PalSoundDb_CueAt` | cue entry by index |
| 0x82840880 | `PalSoundDb_FindWaveIndex` | binary search for a wave id |
| 0x828408E0 | `PalSoundDb_FreeTables` | frees large-db hash tables (over 1,024 entries) |
| 0x82840948 | `PalSoundDb_HashFind` | hash lookup (large db) |
| 0x828409B8 | `PalSoundDb_LinearFind` | binary search (small db, up to 1,024) |
| 0x82840A38 | `PalSoundDb_FindCue` | picks hash or binary search by size |
| 0x82840AE0 | `PalSoundDb_InitHash` | hash table init |
| 0x82840B58 | `PalSoundDb_BuildHash` | builds the hash table for a large db |
| 0x82840C80 | `PalWaveRef_DefaultIds` | default ids 0xFFFF |
| 0x82840CE8 | `PalWaveRef_Init` | wave ref init |
| 0x82840D10 | `PalWaveRef_Stop` | stops the wave and frees its voice |
| 0x82840D80 | `PalWaveRef_Start` | takes a voice and starts the wave |
| 0x82840E00 | `PalWaveRef_SetLoop` | loop flag |
| 0x82840E20 | `PalWaveRef_RequestStop` | stop request |
| 0x82840E60 | `PalWaveRef_IsDone` | voice reports done |
| 0x82840E88 | `PalWaveRef_SetPitch` | pitch |
| 0x82840EA8 | `PalWaveRef_Position` | position |
| 0x82840EC8 | `PalWaveRef_Play` | plays a wave of an instance |
| 0x82840FD0 | `PalBank_RowName` | bank row name |
| 0x82841048 | `PalBank_ResetRow` | resets a bank row |
| 0x828410E8 | `PalCue_InitFromRecord` | cue init from its record |
| 0x82841180 | `PalCue_Reset` | cue reset (volume 1.0) |
| 0x82841220 | `PalCue_FreeWaves` | frees a cue's waves |
| 0x82841C58 | `PalCue_FreeWavesB` | frees a cue's waves |
| 0x82841D38 | `PalCue_ResetState` | cue state reset |
| 0x82841E40 | `PalCue_HasWave` | has a wave id |
| 0x82841E48 | `PalCue_StartOnDeck` | attaches to a deck |
| 0x82841E70 | `PalCue_SetPaused` | pause |
| 0x82841ED0 | `PalCue_IsDone` | done |
| 0x82841F18 | `PalCue_Position` | position |
| 0x82841F20 | `PalCue_SetPitch` | pitch |
| 0x82841F60 | `PalCue_RowNameB` | row name |
| 0x82842398 | `PalCue_Stop` | stop |
| 0x82842438 | `PalParams_Multiply` | multiplies two parameter sets (volume, pitch, ...) |
| 0x82842530 | `PalVec_DistanceAtten` | distance from listener with rolloff |
| 0x828425D8 | `Pal3D_ComputePan` | 3D pan and attenuation of one voice |
| 0x828429A8 | `PalVariation_PickRandom` | variation pick: random |
| 0x82842AD8 | `PalVariation_PickSequential` | variation pick: in order |
| 0x82842BA8 | `PalVariation_PickShuffle` | variation pick: shuffle without repeat |
| 0x82842ED8 | `PalCue_RandomVolume` | random volume within the cue's range |
| 0x82842FB8 | `PalCue_RandomPitch` | random pitch within the cue's range |
| 0x82843000 | `PalCue_PickVariation` | picks the wave by the variation mode |
| 0x82843048 | `PalObj_SetVtable` | vtable 0x82076D6C |
| 0x82843058 | `PalObj_Init` | init |
| 0x828430C8 | `PalXenon_SetVolume` | XAudio voice volume |
| 0x82843100 | `PalXenon_GetVolume` | XAudio voice volume read |
| 0x82843148 | `PalXenon_SetOutputMatrix` | output matrix |
| 0x828431F0 | `PalVoice_InitRecord` | voice record init |
| 0x82843300 | `PalVoice_Teardown` | voice teardown, posts message 0x12 |
| 0x82843410 | `PalVoice_SubmitFirst` | submits the first buffer |
| 0x828434E8 | `PalVoice_Restart` | restarts the voice |
| 0x82843610 | `PalVoice_PitchToRatio` | pitch to frequency ratio |
| 0x82843758 | `PalVoice_PostEnds` | posts messages 0x15, 0x16 |
| 0x828437F0 | `PalVoice_ReadsNeeded` | how many stream reads are needed |
| 0x828438F8 | `PalVoice_TryStop` | stops unless busy |
| 0x82843970 | `PalVoice_SampleRate` | sample rate x ratio |
| 0x82843CC8 | `PalVoice_ApplyFilter` | applies the filter |
| 0x82843E50 | `PalVoice_Volume` | volume |
| 0x82843EB0 | `PalVoice_IsAudibleB` | audible check |
| 0x82843F20 | `PalVoice_IsAudibleC` | audible check (category) |
| 0x82843F90 | `PalVoice_DropRef` | drops a voice reference |
| 0x82844030 | `PalVoiceMgr_SetF4` | sets +0xF4 |
| 0x82844040 | `PalVoiceMgr_InitRecord` | voice manager record init |
| 0x828441F8 | `PalVoiceMgr_Destruct` | destructor |
| 0x82844240 | `PalSource_Unlink` | unlinks a source |
| 0x828442E8 | `PalSource_Link` | links a source |
| 0x82844358 | `PalHash_Find` | open-addressed hash find |
| 0x828443A8 | `PalHash_Insert` | open-addressed hash insert |
| 0x828443E8 | `Mem_ZeroWords` | zero words |
| 0x828444B0 | `PalRolloff_Curve` | rolloff curve value (table 0x82B4E510) |
| 0x828448C8 | `PalCurve_Lerp` | curve lerp |
| 0x828448F8 | `PalCue_Setup` | cue setup |
| 0x82844A20 | `PalCue_StepTimeline` | cue timeline step |
| 0x82844A98 | `PalCue_StartWave` | starts a wave of a cue |
| 0x82844B48 | `PalCue_StopWaves` | stops a cue's waves |
| 0x82844E20 | `PalCue_SetLoopAll` | loop on all waves |
| 0x82844E80 | `PalCue_FindWave` | finds a wave |
| 0x82844EF0 | `PalCue_AnyDone` | any wave done |
| 0x82844F30 | `PalCue_StopAll` | stops all waves |
| 0x82844F80 | `PalCue_FirstWavePosition` | position of the first wave |
| 0x82844FA8 | `PalCue_SetPitchFirst` | pitch of the first wave |
| 0x82845100 | `PalCueVar_SingleWave` | single wave cue |
| 0x828451C0 | `PalCueVar_MultiWave` | multi wave cue |
| 0x82845360 | `PalCueVar_Dispatch` | dispatch by cue kind (0, 1, 2+) |

## Generated helpers (destructors, unwind funclets, empty slots)

Named by pattern, as on the other pages.

| Address | Name | What it does |
|---|---|---|
| 0x8282E258 | `Vt82075F24_DeletingDtor_8282E258` | deleting destructor (vtable 0x82075F24) |
| 0x8282F418 | `Vt82075FBC_DeletingDtor_8282F418` | deleting destructor (vtable 0x82075FBC) |
| 0x8282FE30 | `Vt82075FC0_DeletingDtor_8282FE30` | deleting destructor (vtable 0x82075FC0) |
| 0x82832268 | `Vt8207602C_DeletingDtor_82832268` | deleting destructor (vtable 0x8207602C) |
| 0x828322B0 | `Vt82076034_DeletingDtor_828322B0` | deleting destructor (vtable 0x82076034) |
| 0x828322F8 | `Vt82076038_DeletingDtor_828322F8` | deleting destructor (vtable 0x82076038) |
| 0x82833498 | `Vt820760B4_DeletingDtor_82833498` | deleting destructor (vtable 0x820760B4) |
| 0x82833618 | `Vt820760B8_DeletingDtor_82833618` | deleting destructor (vtable 0x820760B8) |
| 0x82834270 | `Vt820760D8_DeletingDtor_82834270` | deleting destructor (vtable 0x820760D8) |
| 0x82834ED0 | `Vt82076168_DeletingDtor_82834ED0` | deleting destructor (vtable 0x82076168) |
| 0x82835B08 | `DeletingDtor_82835B08` | deleting destructor: runs 0x82835590 then frees |
| 0x82835E80 | `Vt820763BC_DeletingDtor_82835E80` | deleting destructor (vtable 0x820763BC) |
| 0x82839B80 | `Vt82076634_DeletingDtor_82839B80` | deleting destructor (vtable 0x82076634) |
| 0x82839D08 | `Vt820766B0_DeletingDtor_82839D08` | deleting destructor (vtable 0x820766B0) |
| 0x82839D88 | `Vt820766B0_DeletingDtor_82839D88` | deleting destructor (vtable 0x820766B0) |
| 0x8283CFF8 | `Vt82076984_DeletingDtor_8283CFF8` | deleting destructor (vtable 0x82076984) |
| 0x8283D040 | `Vt82076984_DeletingDtor_8283D040` | deleting destructor (vtable 0x82076984) |
| 0x8283D108 | `Vt820769C0_DeletingDtor_8283D108` | deleting destructor (vtable 0x820769C0) |
| 0x8283D150 | `Vt820769C8_DeletingDtor_8283D150` | deleting destructor (vtable 0x820769C8) |
| 0x8283D730 | `Vt820769C0_DeletingDtor_8283D730` | deleting destructor (vtable 0x820769C0) |
| 0x8283D790 | `Vt820769C8_DeletingDtor_8283D790` | deleting destructor (vtable 0x820769C8) |
| 0x8283D7E8 | `Vt82076A24_DeletingDtor_8283D7E8` | deleting destructor (vtable 0x82076A24) |
| 0x82843080 | `Vt82076D6C_DeletingDtor_82843080` | deleting destructor (vtable 0x82076D6C) |
| 0x828431A8 | `Vt82076DAC_DeletingDtor_828431A8` | deleting destructor (vtable 0x82076DAC) |
| 0x82844280 | `Vt82076DF0_DeletingDtor_82844280` | deleting destructor (vtable 0x82076DF0) |
