# Audio, part 2: banks, music decks, the frame's hand-off, one-shots

This page continues [audio.md](audio.md) (events, the `Sounds` table,
radios, starting a cue, stealing a wave). It maps the rest of the
sound layer (0x8235C000-0x8236DFFF) and the Pal engine's music player:

- how sound banks are requested, loaded, kept and dropped;
- the music player's two decks and how one cue crossfades into the next
  (the part the port lacks);
- what the sound frame hands the Pal engine each frame (listeners,
  categories, pause);
- the one-shot pools, the per-object cue limit and the variation pick;
- where the already-ported parts live (music state machine, voice lines,
  distance fade), so nothing is mapped twice.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `audio2-2026-12-02`).

## Where each part stands

| Part | 360 | Port | State |
|---|---|---|---|
| Music state machine (states, transitions, action level) | 0x823633E8, 0x823634E0, 0x823625E8 | `m2-game` `music_machine.rs` | ported from the 360 code |
| Music groups, faction locks, regions | 0x82362750, `MusicRegion_Test` 0x8236DA30 | `music.rs`, `sound_regions` | ported |
| Crossfade between cues (decks, markers, transitions) | `MusicDeck_Switch` 0x8282F230 | `m2-engine` `music_decks.rs` | ported (#1014) |
| Radios | `MusicSources_Update` 0x82362E30 | `music_source.rs`, `mission.rs` | ported; songs drawn at random, never the last (#1014) |
| Voice lines and subtitles | 0x82277B38 and its family | `vo.rs` | ported from the 360 code; how a line is found in its bank: [gaps/support-pilot-lines.md](gaps/support-pilot-lines.md) |
| Distance fade | 0x828424A0, 0x828375F8 | `audio.rs` `Falloff` | ported |
| Bank requests and residency | `SoundBanks_*`, `ResReg*_Load` | banks read by name when needed | not needed as such (below) |
| One-shot pools, cue limit, variations | 0x8235EEB8, 0x82362470, 0x82361AE8 | `m2-engine` `sound_limits.rs`, `m2-alpha` `sound.rs` | ported (2026-12-02) |

## Banks (Traced)

The sound system keeps a table of **65 bank slots** (at the bank
manager, global 0x831343E4). A slot holds a name, a kind, a state, a
"requested" flag, a timer and the wave pool tier. The states are:
0 free, 1 requested, 2 (in between), 3 loaded, 4 releasing.

- **Requesting** (`Sound.LoadBank` and friends reach 0x82365458): the
  slot is found or taken, and the resource manager is asked for it.
  Asking for a `SoundBank` (kind 0x9F8BCA10) also asks for the
  `SoundDb` of the same name (0xE5273C14). A callback, when given, goes
  in a 128-entry list and is called when the request settles.
- **Loading** (registry loaders, see the `SoundBank`, `SoundDb`,
  `WaveBank`, `MusicMarkers` and `MusicTransitions` rows in
  [game-flow.md](game-flow.md)): `ResRegSoundBank_Load` (0x82364450)
  reads the bank; if no memory is left the request is dropped
  (`SoundBank_DropRequest` 0x823650C8). Each loaded resource is queued
  for the Pal engine (`PalQueue_PushAdd` 0x82365200). A `WaveBank`'s
  waves go into one of the wave pools (`ResRegWaveBank_Load`
  0x823661D0), by the tier `SoundBank_PoolTier` (0x82364B90) gives.
- **Settling**: `SoundBank_OnLoaded` (0x82365838) marks the slot loaded.
  When the bank belongs to the vehicle the player drives, the vehicle's
  engine sound is started again, so a car entered before its bank
  arrived still sounds.
- **Timeout**: a request still pending after **20 s** is dropped
  (`SoundBanks_Update` 0x82364828, constant 0x820BB204).
- **Wanted lists**: two lists say which banks should be in memory: 20
  for the level (`SoundBanks_RequestWanted` 0x82364E00,
  `SoundBanks_ReleaseUnwanted` 0x82364D38) and 12 resident ones
  (`SoundBanks_RequestResident` 0x82365DA0,
  `SoundBanks_ReleaseUnwantedResident` 0x82365CD8). Each frame, anything
  loaded that no list wants is released, and anything wanted is asked
  for.
- **Vehicles and kit**: on getting into a seat,
  `SoundBanks_RequestSeatBanks` (0x82361510) asks for the bank of each
  item the seat uses; with exactly one, also the primary weapon's.
  `SoundBanks_RequestChildBanks` (0x82361398) asks for attached items'
  banks.
- **Level end**: `SoundBanks_AllReleased` (0x82364680), polled by the
  unloading game states, releases everything and answers true only when
  nothing is loaded or pending.
- **Ready test**: `SoundBanks_IsReady` (0x82364ED8) is true when a name
  has both its `SoundBank` and its `WaveBank` loaded.

**Wave pools** (Traced). Wave data lives in three fixed-block pools
(`SoundPools_Create` 0x8236A958, `SoundPool_Init` 0x8236AE00). A request
takes a block from the smallest pool whose block fits
(`SoundPools_Alloc` 0x8236AA28). The layout can change between levels
(`SoundPools_SetLayout` 0x8236AD00). The pools' block sizes are Open.

**For the port.** The PC has the memory to keep banks, so the slot
table, the pools and the timeout need no copy. What does matter:
a `SoundBank` brings its `SoundDb` with it, a car's engine sound must
start once its bank is there, and nothing should play from a bank the
level has released.

## Music decks and crossfades (Traced)

The music player (global 0x82E7D600) has **two decks** and an overlay.
Each deck plays one streamed cue. `MusicPlayer_IsBusy` (0x8282E2C0) is
true while either deck is doing anything.

A change of cue (`MusicDeck_Switch` 0x8282F230, asked for by the sound
frame) goes like this:

1. The idle deck is the incoming one, the playing deck the outgoing one.
2. `MusicDeck_PlanTransition` (0x8282F080) works out:
   - **the exit point**: the outgoing cue's next exit marker after its
     play position, from its `MusicMarkers` table
     (`MusicMarkers_NextExit` 0x8282EB38);
   - **the entry point**: a random entry marker of the incoming cue
     (`MusicMarkers_PickEntry` 0x8282ED68, the engine's own random
     numbers);
   - **two fade lengths** from the entry in the `MusicTransitions` table
     for (outgoing cue, incoming cue, exit marker, entry marker)
     (`MusicTransitions_Find` 0x8282E9A0), or 5 s and 5 s without one
     (0.2 s and 0.2 s when immediate). **`MusicDeck_Switch` never reads
     these two values back**: only the exit and entry points are kept.
   - When the change is immediate, or the cue has no exit marker, the
     exit point is now.
3. The incoming deck loads its cue at the entry point and waits (state 4).
   The outgoing deck keeps playing (state 5).
4. Each frame (`MusicDeck_Update` 0x8282E6C8), the outgoing deck checks
   its play position. When it reaches the exit point (or the cue has
   looped back to within 0.07 s of its start when the exit is 0), it
   starts the incoming deck's fade-in (`MusicDeck_StartLinked`
   0x8282E4B0) and begins its own fade-out.
5. A fade-in raises the deck's level from 0 to 1 linearly (state 2). A
   fade-out lowers it from 1 to 0 linearly and then stops the cue
   (state 3). The two run at once: a crossfade. Both use the deck's own
   fade length (+0x14): **1.5 s** when the player is set up (0x8282EEB8,
   constant 0x82003D00), and **0.5 s** from the first time the deck goes
   idle (`MusicDeck_Reset` 0x8282E570, constant 0x82001AE8). Nothing
   else writes it, so in play every crossfade is 0.5 s.
6. When a deck's cue ends on its own, the deck goes idle (state 1).

`MusicPlayer_SetPaused` (0x8282E5E8) pauses and resumes both decks. The
overlay (`MusicPlayer_Overlay` 0x8282E650) plays a third cue over the
decks; what uses it is Open.

What asks for an immediate change is Inferred: the sound frame passes a
flag with the cue (`Sound_CommitToPal` 0x8236BE50, fields +0x148 to
+0x14C), and the state machine's transitions carry a sync value
(`Sound.AddMusicTransition`'s fourth argument); that the two are the
same is not traced.

The marker and transition tables come from the `MusicMarkers` and
`MusicTransitions` resources (kinds 0xE8DF4D87 and 0xC122545A). They are
read whole and handed to the music player (`Sound_ApplyPalQueue`
0x8236C810). Their layout, as the lookups read it: a list of cues, each
with a list of markers of 12 bytes (a start time, an end time and an id);
and a list of (from, to) pairs, each with entries of 16 bytes (exit
marker id, entry marker id, and the two fade lengths). The byte layout
beyond that is Open until a parser checks it against the data.

**For the port.** `music.rs` starts a new cue at once. The game instead
keeps the old cue to its next marker and crossfades over 0.5 s (the
`MusicTransitions` lengths are computed but never used). This is the most audible difference left
in the music.

## Radios: the next song (Traced)

`MusicSource_PickRandomCue` (0x82363300), called by `MusicSource_Step`
when a radio needs its next song, picks **at random** among the
playlist's cues, leaving out the one that just played (when there are
at least two). `MusicSource_Step` (0x82363230) asks for it once the song
before has ended and the playlist's wait has passed (0 on every playlist
the scripts make). The port does the same (`m2-alpha` `mission.rs`), waits
the 1.5 s of [audio.md](audio.md#radios-musicsources_update-0x82362e30), and
keeps to the states a radio may take over from; what still differs is in
[GAPS.md](GAPS.md) (Radios).
Several songs are mixed cues of one track over a record of another name
(`MU_SRC_UP_OP_04_for_HQ`, `mu_src_civ`).

## The frame's hand-off to Pal (Traced)

Game code never calls the Pal engine directly. The sound frame fills
command lists, and `Sound_CommitToPal` (0x8236BE50) applies them in
order:

1. the queued bank adds and removes, and the music player's markers and
   transitions (`Sound_ApplyPalQueue` 0x8236C810);
2. the listeners (`Sound_UpdateListeners` 0x8236B220): one Pal listener
   per local player, each given its position, orientation and
   **velocity** (`Sound_SetListener` 0x8236B128: the position's change
   over the frame time);
3. four global values, then the category commands (set a level, fade
   it, set a pitch: `Sound_ApplyCategoryCommands` 0x8236C6D8);
4. emitters, cues, the music change and pause (above);
5. Pal's own frame (`PalEngine_Update` 0x82831B78).

The listener's velocity reaching Pal suggests pitch shift with motion
(Doppler), but no code that changes pitch from it has been traced; that
stays Open, and the port has none.

`PalSoundSource_Update` (0x8283CAB0) also eases a source's level up to
its target: when the gap is at least 0.1 it closes it at 10 × the gap
per second; a smaller gap is closed at once. It only rises this way.

## One-shots, the cue limit and variations (Traced)

- **One-shot pools.** Two pools of **10 slots** keep short sounds
  (`SoundOneShots_Update` 0x8235EEB8). A new one takes a free slot, or
  the oldest slot whose level is not above the new one's
  (`SoundOneShots_PickSlot` 0x823620B0); if none, it is not played. The
  slot's previous cue is stopped first (`SoundOneShots_Post`
  0x82361DB8).
- **What goes in the pools.** The frame's three loudest contacts (by the
  two bodies' mass) and three loudest hits (by the damage cell), kept by
  0x82361CE8; contacts go in the first pool, hits in the second. A
  slot's value is the sound's level times that priority. Slots age one
  a frame; a finished sound frees its slot (0x82361EE0). The walk for
  the oldest starts at slot 0, so when no slot is older than slot 0 and
  slot 0 is louder, the sound is dropped.
- **Same cue on one object.** The engine counts how many times each of
  an object's cues is playing (50 objects, 5 cues each). A **fourth**
  start of the same cue stops one first (`SoundCueRefs_Add` 0x82362470),
  so at most three overlap. The stop takes the **oldest** copy: an
  emitter keeps its voices in the order they started (0x82366AC0) and
  the stop takes the first that matches (0x82366C28). Only the engine's
  own object sounds count (event type 6: shots and the other item
  sounds); the scripts' `Sound.CueSound` posts type 4 and is not
  limited. A finished sound counts down (0x82362378).
- **Variations.** `Sound_PickVariation` (0x82361AE8) picks a variation
  0 to 4 for a key; when that would repeat the key's last pick, it
  takes 5 instead. A key seen for the first time picks 0 to 5. It keeps
  the last 6 keys. The key is the object's sound set, and the pick
  belongs to the object: the last 15 objects keep theirs (a ring,
  0x82360FA8). The variation is the item sound's parameter,
  `variant_1` to `variant_6` (table 0x820B81B0), which picks the
  assault rifles' six `Sounds` rows for a soldier's shot.
- **Near the listener.** `SoundEmitter_ProximityTrigger` (0x8236DD78)
  starts an object's cue 0x390ADD0A when it comes within **30 m** of the
  listener (with a random gate) and stops it beyond 30 m.

## Game events that post sounds (Traced; names Open)

Besides the contacts and vehicles in [audio.md](audio.md), these post
events by handle hash (the names behind the hashes are not known):

| Function | When | Events |
|---|---|---|
| `SoundEvt_PlayerItemStart` / `Stop` 0x8235D510, 0x8235D660 | the player's item changes (player modes 0x8242F958) | 0x6EB5104A, 0xAD41D244, 0x907432FE |
| `SoundEvt_Kind9Start` / `Stop` 0x8235D7A8, 0x8235D8A0 | physics code 0x82161460 | 0x2E84F595, 0xD28B2BD5, 0xC9E4D13F |
| `SoundEvt_OnToggleMessage` 0x8235DA68 | messages 0x09F74D09 / 0xA6261E63 | 0x1A1E4729 |
| `SoundEvt_OnItemMessage` 0x8235DBA0 | animation clip events of category `sound`, `sound_surface`, `sound_weapon` (`sound_chatter` goes to chatter; [animation-events.md](animation-events.md)) | 0x4DFAB0F8 |
| `SoundEvt_OnPairMessage` 0x8235DEA8 | messages 0x614DB965 / 0x4BE8214B | 0x61D2DF79, 0xDE626C54, 0x3CB0298A |
| `SoundEvt_OnStateChange` 0x82360EA0 | state 2, state 5 | 0x60FEBEA0, 0xC4DBFA5C |
| `VehicleSound_OnGearChange` 0x823684A0 | a gear change | 0x54E788B1 |
| `VehicleSound_OnThrottleSign` 0x823685B8 | the throttle changing sign | 0x3C4E6551, 0xA99C0571 |
| `Sound_OnObjectRemoved` 0x8235FB78 | an object going away | stop all, 0xA98C2ECB |

## Port checklist

1. **Music crossfades** (the main gap):
   - parse `MusicMarkers` in `m2-assets` (kind 0xE8DF4D87), checking
     the layout above against the data;
   - give the music two decks; on a change, hold the old cue to its next
     exit marker, start the new one at a random entry marker, and fade
     both linearly over 0.5 s (the deck's length; 1.5 s only before a
     deck has first gone idle). `MusicMarkers` is needed;
     `MusicTransitions` is not, since its lengths are never used.

   Measure: on a change from `explore` to `action`, the old cue keeps
   playing to a marker and the two overlap for 0.5 s;
   today the new cue cuts in at once.
2. **Radios**: pick the next song at random, never the one just played.
3. **Cue limit** (done 2026-12-02, for shots): at most three of the
   same cue on one object.
4. **Variations** (done 2026-12-02): 0 to 4, with 5 in place of a
   repeat; kept per shooter.
5. **One-shot pools** (done 2026-12-02): two pools of 10; take a free
   slot or the oldest no louder, else drop.
6. **Source fade-in** (done 2026-12-11, `m2-engine` `audio.rs`
   `ease_source`): ease up at 10 × the gap per second above a 0.1 gap.
   Inferred: a new sound starts at its level, not from silence.
7. **Banks**: not needed as such: the port reads a bank by name when a
   sound needs it, so nothing waits on a bank's arrival.
8. Already done, nothing to port: the state machine, voice lines, the
   distance fade, wave stealing.

## Function index

Bank manager: `SoundBanks_AllReleased` 0x82364680,
`SoundBanks_ReleaseUnwanted` 0x82364D38, `SoundBanks_RequestWanted`
0x82364E00, `SoundBanks_ReleaseUnwantedResident` 0x82365CD8,
`SoundBanks_RequestResident` 0x82365DA0, `SoundBanks_IsReady` 0x82364ED8
(copy 0x82364FD0), `SoundBank_DropRequest` 0x823650C8,
`SoundBank_OnLoaded` 0x82365838, `SoundBank_Track` 0x82365988,
`SoundBank_PoolTier` 0x82364B90, `PalQueue_PushAdd` 0x82365200,
`PalQueue_PushRemove` 0x82365330, `SoundBanks_RequestSeatBanks`
0x82361510, `SoundBanks_RequestChildBanks` 0x82361398.

Registry loaders: `ResRegMusicMarkers_Load` 0x82363FA0,
`ResRegMusicTransitions_Load` 0x823641F8, `ResRegSoundBank_Load`
0x82364450 / `_Unload` 0x823645F8, `ResRegSoundDb_Load` 0x82365F70,
`ResRegWaveBank_Load` 0x823661D0 / `_Unload` 0x82366448; destructors
0x82363F58, 0x823641B0, 0x82364408, 0x82365F28, 0x82366188.

Wave pools: `SoundMem_Alloc` 0x8236A888, `SoundPools_Create` 0x8236A958,
`SoundPools_Free` 0x8236A9C8, `SoundPools_Alloc` 0x8236AA28,
`SoundPools_Release` 0x8236ABD0, `SoundPools_SetLayout` 0x8236AD00,
`SoundPool_Init` 0x8236AE00, `SoundPool_Free` 0x8236AF40,
`SoundPool_Take` 0x8236B020, `SoundPool_Dtor` 0x8236A788.

Frame and set-up: `Sound_Shutdown` 0x8235C0A8, `Sound_LevelUnload`
0x8235C548, `Sound_LevelStart` 0x8235D258, `Sound_ReapplyCategoryFlags`
0x8235C820, `SoundCategory_Index` 0x8235E9B8, `Sound_PushGlobalParams`
0x8235C908, `Sound_InitPal` 0x8236B3A0, `Sound_AllocTables` 0x8236BA20,
`Sound_ResetCommands` 0x8236BDD8, `Sound_CommitToPal` 0x8236BE50,
`Sound_ApplyCategoryCommands` 0x8236C6D8, `Sound_ApplyPalQueue`
0x8236C810, `Sound_UpdateListeners` 0x8236B220, `Sound_SetListener`
0x8236B128, `Sound_ListenerDistance` 0x8236DE90, `SoundStream_Open`
0x8236B808.

Messages and emitters: `SoundMsgQueue_Push` 0x8235D418, `SoundMsgs_Drain`
0x823600C0, `SoundMsgs_Unsubscribe` 0x82360228, `SoundMsgs_Compact`
0x82360370, `SoundEmitter_Remove` 0x82360308, `SoundContact_PairSeen`
0x8235E088, `SoundEmitter_ProximityTrigger` 0x8236DD78.

One-shots and limits: `SoundOneShots_Update` 0x8235EEB8,
`SoundOneShots_Post` 0x82361DB8, `SoundOneShots_PickSlot` 0x823620B0,
`SoundOneShots_Age` 0x82361BF0, `SoundOneShots_OnFinished` 0x82361EE0,
`SoundCueRefs_Add` 0x82362470, `SoundCueRefs_Remove` 0x82362378,
`Sound_PickVariation` 0x82361AE8, `Sound_KeepTopTen` 0x82362278.

Music: `Music_Reset` 0x82362A30, `MusicSources_Remove` 0x82362BE0,
`MusicStream_Update` 0x82362D60, `MusicSource_PickRandomCue` 0x82363300,
`MusicRegion_Test` 0x8236DA30; Pal music player `MusicDeck_Switch`
0x8282F230, `MusicDeck_PlanTransition` 0x8282F080,
`MusicTransitions_Find` 0x8282E9A0, `MusicMarkers_NextExit` 0x8282EB38,
`MusicMarkers_PickEntry` 0x8282ED68, `MusicDeck_Update` 0x8282E6C8,
`MusicDeck_Start` 0x8282E360, `MusicDeck_BeginFadeIn` 0x8282E3D0,
`MusicDeck_Stop` 0x8282E438, `MusicDeck_Reset` 0x8282E500,
`MusicDeck_StartLinked` 0x8282E4B0, `MusicPlayer_Update` 0x8282EF48,
`MusicPlayer_SetPaused` 0x8282E5E8, `MusicPlayer_Overlay` 0x8282E650,
`MusicPlayer_IsBusy` 0x8282E2C0, `MusicPlayer_CurrentCue` 0x8282E2E8,
`MusicPlayer_SetMode` 0x8282E2B8, `MusicPlayer_SetCallback` 0x8282E5B0,
`MusicPlayer_ClearCallback` 0x8282E5D0.

Vehicles: `VehicleSound_OnGearChange` 0x823684A0,
`VehicleSound_OnThrottleSign` 0x823685B8, `VehicleSound_WheelLoads`
0x82368760, `VehicleSoundState_Init` 0x82368B60,
`VehicleSound_ParamsHeli` 0x82369BE0, `VehicleSound_ParamsWheeled`
0x82369F68, `VehicleSound_ParamsOne` 0x8236A4C0, `SoundTable_FindRow3`
0x82368BF8.

Pal engine: `PalEngine_Init` 0x82830B28, `PalEngine_Update` 0x82831B78,
`PalEngine_PlayCue` 0x828316F8, `PalEngine_AddBank` 0x82831F00,
`PalEngine_RemoveBank` 0x82832048, `PalEngine_AddWaveBank` 0x82830FB0,
`PalEngine_RemoveWaveBank` 0x82831FA0, `PalEngine_AddSoundDb`
0x8282F8D0, `PalEngine_RemoveSoundDb` 0x82831080, `PalListener_Enable`
0x8282F628, `PalListener_Disable` 0x8282F670, `PalListener_Set`
0x8282F6B8, `PalListener_Get` 0x8282F6F8, `PalInstance_PlayPosition`
0x82830AB0, `PalInstance_SetPausedById` 0x828318A0,
`PalInstance_SetVolumeById` 0x82831DC8, `PalMixer_Reset` 0x82830FA0.

## Still open

- The byte layout of `MusicMarkers` and `MusicTransitions` in the data.
- Whether the immediate flag of a music change is the transition's sync
  value.
- Whether Pal shifts pitch with the listener's velocity (Doppler).
- The wave pools' block sizes and counts; what the music overlay plays.
- The names behind the event hashes in the table above.
