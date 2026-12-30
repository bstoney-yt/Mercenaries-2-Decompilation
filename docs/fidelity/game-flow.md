# Game flow, start-up loading and resource registries

How the 360 program moves between its top-level game states (shell,
loading, in game, pause and so on), what it does at start-up before the
shell appears, and the per-kind registries that hold every loaded
resource. This is the gameplay half of the 0x82200000-0x8222FFFF block.
Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02).

## Summary

- The game runs **one game-flow state at a time** from a list of 18
  state objects. Each has a name hash and Enter, Exit and Update
  handlers. Code and scripts ask for a state by hash. The machine switches
  at the start of the next frame (Traced).
- Ten state names are recovered from strings: `Shell`, `Loading`,
  `InGame`, `Pause`, `PDA`, `Cinematic`, `Lobby`, `Online`, `Attract`,
  `Reset`. Four more come from hashing likely names: `UnloadShell`,
  `Unloading`, `WaitForPlayer`, `WaitForStreaming`. `WaitForTether`
  (0x9B7AD367) is matched from `MrxState`'s request. Three remain hashes
  (0x53056C27, 0x6D19FA15, 0x38929BF7).
- A single-player start runs `UnloadShell` -> `Loading` ->
  `WaitForPlayer` -> `WaitForStreaming` -> `InGame` (Traced from the
  requests each update makes).
- **Correction for the port:** the load cover (`m2-alpha` `cover.rs`)
  calls 0x8220FB70 / 0x8220FEC8 "Loading" and 0x8220F8B8
  "WaitForStreaming". The state list shows that those handlers belong to
  the unresolved states 0x6D19FA15 and 0x53056C27. The real `Loading`
  is 0x8220E828 / 0x8220E950 / 0x8220EAA0, and the real
  `WaitForStreaming` is 0x8220EE80 / 0x8220EFD8 / 0x8220F0D0 (Traced,
  below).
- Start-up reads `d:\first.ini` (heap sizes) and `multiplayer.ini`, opens
  `loading.wad`, `loading-patch.wad` and the main and patch wads through a
  small step machine, and loads the core Font, Animation, Model and
  Scaleform resources before the shell (Traced).
- Every resource kind (37 of them, from `AnimationTable` to `Texture`)
  has a **registry**: an open-addressing table from the resource's name
  hash to its object, with Find, FindOrCreate, Remove and Create
  (Traced). The kind is the name hash of the kind's name (`Model` ->
  0x5B724250, `Path` -> 0xBCFE6314).

## The game-flow machine (Traced)

**State objects.** The states are static objects at 0x82DB5C54 to
0x82DB5D70. Each one starts with its vtable and then its name hash, and
some have counters and a clock after that. `GameFlow_RegisterStates`
(0x82216750, called from the start-up ini reader) adds them one by one
(0x822175F0) to the list at 0x831340E0. `GameFlow_EnterState` (0x822174A0)
finds the state whose hash (+4) matches the request. This list is what
proves which handlers belong to which hash.

Each state vtable has seven slots: deleting destructor, Enter, Exit, a
message slot (`Reset` alone uses it), Update, and two flags that return
constant true or false.

**Requests.** `GameFlow_Request` (0x822134F0) queues {state hash,
argument} under a lock (0x83207584), up to 20 requests, for every
listener bit set in 0x83207404. `GameFlow_Update` (0x82216BA0) runs every
frame:

1. On its first run it takes a listener bit.
2. It drains its requests (`GameFlow_PopRequest` 0x8221F1B0). For each
   one that names a different state, it calls the current state's Exit
   (`GameFlow_ExitState` 0x82217578) and then the new state's Enter. Both
   changes are also posted to a second queue (0x83207588) with
   0xDB41017D (exit) or 0x9DA97065 (enter) and the state hash.
3. It adds the frame time to the state clock (0x83133EDC) and calls the
   current state's Update.
4. In `InGame` it runs `GameFlow_CheckPauseButton` (0x82216EA8). Pad
   button 0x17, or a system request, asks for `Pause` with an argument.
   A system request needs `InGame` (or 0xFA62754E, `PDA`) for more than
   0.5 s (0x820D9EDC) and the scripts' `IsLocked` flag clear.
5. `GameFlow_CheckAutoPause` (0x82217010) asks for `Pause` once when a
   pad check fails, except in `Shell` and `Attract` and the loading
   states, and unless `IsLocked` is set.

### The states

| Hash | Name | Vtable | Enter | Exit | Update | What the update does |
|---|---|---|---|---|---|---|
| 0x51BFF7B1 | `Shell` | 0x820D1108 | 0x8220D920 | 0x8220DA48 | 0x8220DAF8 | Front-end pad input (`ButtonPress`, `ButtonReleased` script events per pad), storage rescan. |
| 0x20BC86EA | `UnloadShell` | 0x820D1220 | 0x82211AC0 | 0x82211BA0 | 0x82211C48 | Nine steps: wait up to 2 s for the loading movie, release the shell's resources, reopen the wads, wait for the resource manager, start the level, then ask for `Loading`. |
| 0x96FB0F27 | `Loading` | 0x820D1140 | 0x8220E828 | 0x8220E950 | 0x8220EAA0 | After 2 s shows the loading screen. Posts `CloseShell` once. Counts frames with the resource manager idle (pending +0x814 and in flight +0x824 both 0) and the scripts' imports idle. After 10, if the table at 0x836580DC (the pending wakes) holds fewer than 5 records, asks for `WaitForPlayer`. |
| 0x05CE7A0C | `WaitForPlayer` | 0x820D115C | 0x8220EC98 | 0x8220ED98 | 0x8220EE30 | Asks for `WaitForStreaming` once 0x82467A38 reports a player (count above 0). |
| 0x7E289119 | `WaitForStreaming` | 0x820D1178 | 0x8220EE80 | 0x8220EFD8 | 0x8220F0D0 | Counts frames and time. After 10 frames with four resource-manager counters (+0x4C370 block) at 0, a single-player game asks for `InGame` when the table at 0x836580DC (the pending wakes, [hibernation.md](hibernation.md)) is empty. A networked game posts the script event `SafeEnter` instead. After 30 s (0x82B7CBA4) it asks for `InGame` anyway. Enter sets the flag the pause menu and the PDA set (0x83133EEB) and Exit clears it: `Frame_UpdateClock` (0x82217EB0) then gives the game no time, and only the real clock runs. The port does the same (`Mission::world_stopped`, `Game::stopped`). Its Enter and Exit set four per-pad values (1000 on enter, 850 on exit) and, in a networked game, post `SafeEnter` / `SafeExit`. |
| 0x6D19FA15 | ? | 0x820D11CC | 0x8220FB70 | 0x8220FE38 | 0x8220FEC8 | Holds the players. Counts quiet ticks (see [streaming.md](streaming.md#the-loading-wait-recovered-code)), and at 10 lets them go and asks for `WaitForStreaming`. Only the Lua native `Sys.FlushAssets` (0x82345208) asks for it, and no shipped script calls that native. |
| 0x53056C27 | ? | 0x820D1194 | 0x8220F730 | 0x8220F808 | 0x8220F8B8 | Asks for `InGame` after 10 frames or 30 s. |
| 0x9B7AD367 | `WaitForTether` | 0x820D11B0 | 0x8220F948 | 0x8220FA08 | 0x8220FA90 | After 30 s, or when a network flag is set, posts `SafeExit` and asks for `InGame`. |
| 0x7D0B162C | `Unloading` | 0x820D1204 | 0x822101F8 | 0x822102A0 | 0x82210480 | Shows the loading movie and unloads (Inferred from its Enter). |
| 0xFDC8B95E | `Reset` | 0x820D11E8 | 0x822122B0 | 0x82212300 | 0x82212468 | The level load step (see [script-events.md](script-events.md)); also has a message handler 0x8226F488. |
| 0x38929BF7 | ? | 0x820D123C | 0x82212728 | 0x822127A8 | (none) | Raises the loading flag. |
| 0x9AC591FB | `Lobby` | 0x820D1258 | 0x82212820 | 0x822128B0 | 0x82212920 | Pad input and the online queue. |
| 0x72558BE0 | `Online` | 0x820D1308 | 0x82212BE0 | 0x82212C08 | 0x82212C30 | Pad check and the online queue. |
| 0x57B5E35A | `InGame` | 0x820D13B8 | 0x82212CA0 | 0x82212CF0 | 0x82212D20 | Play. |
| 0xB8CB300C | `Cinematic` | 0x820D13D4 | 0x82212D30 | 0x82212DE0 | 0x82212E90 | Pad input; can ask for `InGame`. |
| 0xFA62754E | `PDA` | 0x820D13F0 | 0x82213070 | 0x822130A8 | 0x822130D0 | Can ask for `InGame`. Enter sets 0x83133EEB, as `WaitForStreaming` does, and arms the sound pause (0x82C4CB0A); Exit clears the flag. The clock stands only while no network session is active (0x82DE698D, which `Net.IsActive` 0x823283B8 returns). The port: [the PDA's pause](gaps/pda-pause-and-pan-sound.md). |
| 0xEE0915FC | `Attract` | 0x820D140C | 0x82213120 | 0x822131D0 | 0x82213278 | Pad input. |
| 0xC8192FE5 | `Pause` | 0x820D1124 | 0x8220E0D0 | 0x8220E308 | 0x8220E440 | Pause menu pad input; asks for `InGame` on close (`requestClose`). |

Deleting destructors: 0x82213A08, 0x82213A50, 0x82213A98, 0x82213AE0,
0x82213B28, 0x82213B70, 0x82213BB8, 0x82213C00, 0x82213C48, 0x82213C90,
0x82213CD8, 0x82213D20, 0x82213D68, 0x82213DD0, 0x82213E38, 0x82213E80,
0x82213EC8, 0x82213F10 (`GameState<Name>_DeletingDtor`).

## Start-up loading (Traced)

`Game_Main` 0x823984C0 reads the ini files below, registers the asset
types and then runs `Game_Frame` 0x82398358 forever; each frame steps the
clock with the previous frame's measured time
([interaction-tables.md](interaction-tables.md)).


- `Boot_ReadFirstIni` (0x82218070) reads `d:\first.ini`: the heap sizes
  (`Main`, `Network`, `Script`, `Sound`, `DeviceHeap`) and start-up
  switches. It also registers the game-flow states.
- `Boot_ReadMultiplayerIni` (0x822189F8) reads `multiplayer.ini` and a
  second ini if present, applies two built-in default blocks, and, when
  enabled, caches the wads on the console's drive (`Install_CacheWads`).
- `WadLoad_Step` (0x82215898) opens the archives in order, one per step,
  each waiting for its open to finish: `loading.wad` (steps 0-1),
  `loading-patch.wad` (`WadLoad_LoadingPatch` 0x82215F10, 2-3),
  `<name>.wad` (`WadLoad_Main` 0x82215C80, 4-5), `<name>-patch.wad` (6-7),
  an optional alternate path (`WadLoad_Alternate` 0x82215BB0, 8-9), a
  second `<name>.wad` (`WadLoad_Second` 0x82215D58, 10-11) and its patch
  (`WadLoad_SecondPatch` 0x82215E30). A cancel (mode 3) closes every
  archive still opening.
- `Boot_LoadCoreResources` (0x822156C8) asks the resource manager for
  the Font, Animation, Model and Scaleform kinds, pumps it until it is
  idle, runs the loader object 0x82BCE600 through two phases, and then
  enters the shell level when the level name is `shell`.

For the port: our loader reads the PC wads directly
(`m2-assets`). The order above matters only for which archive's copy of
a resource wins (patch after main). That is already how `m2-assets`
stacks patch wads.

## Resource registries (Traced)

Each resource kind has one registry object (static, for example `Model`
at 0x82C65428 and `Path` at 0x82C69F10). Its vtable has nine slots:

| Slot | What it does |
|---|---|
| 0 | Deleting destructor (puts the base vtable 0x820D20FC back). |
| 1 | `Kind`: returns the kind hash (the name hash of the kind's name). |
| 2 | `Find(key)`: the key is {name hash, kind}. A wrong kind returns 0. Otherwise the name hash is looked up in the table, and a found resource gets flag 2 at +0x16 (Inferred: "used"). A miss returns the registry's default entry (+8). |
| 3 | `FindOrCreate(key)`: as Find, but a miss calls slot 7 to make the resource, inserts it and adds 1 to the count (+4). |
| 4 | `Remove(resource)`: takes the name hash out of the table (the per-kind `Unlink` re-inserts the run of keys after it) and then calls slot 8. |
| 5 | A constant (16 or 32; shared with the component tables' record-size functions). |
| 6 | `At(i)`: the resource in slot *i* if that slot's key is set, else 0 (shared by kinds of the same size). |
| 7 | `Create(key)`: allocates the kind's resource object, writes the base header and then the kind's own vtable. |
| 8 | `ResReg_DestroyResource` (0x82221BA0, shared): calls the resource's deleting destructor. |

The table is open addressing: values at +0xC, keys after them, with 32
slots for most kinds and 256 for the larger ones (the key array then
starts at +0x40C). The lookup and insert helpers are 0x82855778 and
0x82855900.

**Resource header** (every kind, base vtable 0x820C96C8): name hash
(+4), kind (+8), zeroed counters (+0xC to +0x12), flags (+0x16; Create
keeps bits 0x60 and sets 0xE18).

Kind names come from the type-name strings. Three hashes are not in the
program's strings, so their names are Inferred from the order of the
type-name table (`Scaleform`, `Block`, `VfxTextureDict`).

| Kind | Hash | Registry vtable | Kind getter | Find | FindOrCreate | Remove | Unlink | Create | Object size |
|---|---|---|---|---|---|---|---|---|---|
| `AnimationTable` | 0x207359C7 | 0x820D1B98 | 0x82410A98 | 0x82220108 | 0x82220198 | 0x82220268 | 0x822277D0 | 0x82220310 | 0x84 |
| `SequenceTable` | 0xACCE47F2 | 0x820D1BBC | 0x82214848 | 0x82220448 | 0x822204D8 | 0x822205A8 | 0x822278E0 | 0x82220608 | 0x3C |
| `TransitionTable` | 0x5CC0D3D4 | 0x820D1BE0 | 0x822148B8 | 0x822206E0 | 0x82220770 | 0x82220840 | 0x822279F0 | 0x822208E8 | 0x20 |
| `Config` | 0x980F0717 | 0x820D1C04 | 0x822209A8 | 0x822209B8 | 0x82220A48 | 0x82220B18 | 0x82227B00 | 0x82220B78 | 0x478 |
| `Font` | 0x99E77ACE | 0x820D1C28 | 0x821FCF10 | 0x82220C48 | 0x82220CD8 | 0x82220DA8 | 0x82227C10 | 0x82220E08 | 0x4C |
| `Havok` | 0x2CCFD684 | 0x820D1C4C | 0x82220F00 | 0x82220F10 | 0x82220FA0 | 0x82221070 | 0x82227D20 | 0x822210D0 | 0x18 |
| `HumanStateTable` | 0xECE70371 | 0x820D1C70 | 0x82423DD0 | 0x82221190 | 0x82221220 | 0x822212F0 | 0x82227E30 | 0x82221350 | 0x30 |
| `Layer` | 0xE6B81A54 | 0x820D1C94 | 0x82221430 | 0x82221440 | 0x822214D0 | 0x822215A0 | 0x82227F40 | 0x82221600 | 0x1C |
| `LineRegion` | 0x6310807F | 0x820D1CB8 | 0x821AF270 | 0x822216C8 | 0x82221758 | 0x82221828 | 0x82228050 | 0x82221888 | 0x48 |
| `Model` | 0x5B724250 | 0x820D1CDC | 0x821C2620 | 0x82221970 | 0x82221A00 | 0x82221AD0 | 0x82228160 | 0x82221B30 | 0xD4 |
| `Scrub` | 0x600B904E | 0x820D1D00 | 0x821F7520 | 0x82221BC8 | 0x82221C58 | 0x82221D28 | 0x82228270 | 0x82221D88 | 0x38 |
| `Scaleform` (Inferred) | 0xFE0E8320 | 0x820D1D24 | 0x82221DF8 | 0x82221E08 | 0x82221E98 | 0x82221F68 | 0x82228380 | 0x82221FC8 | 0x20 |
| `Binary` | 0x8F0A54E2 | 0x820D1D48 | 0x82222090 | 0x822220A0 | 0x82222130 | 0x82222200 | 0x82228490 | 0x82222260 | 0x20 |
| `Foliage` | 0x34612F86 | 0x820D1D6C | 0x821ADBA0 | 0x82222328 | 0x822223B8 | 0x82222488 | 0x822285A0 | 0x822224E8 | 0x18 |
| `Block` (Inferred) | 0x4D7D30C4 | 0x820D1D90 | 0x821D2038 | 0x822225A8 | 0x82222638 | 0x82222708 | 0x822286B0 | 0x822227B0 | 0x78 |
| `Path` | 0xBCFE6314 | 0x820D1DB4 | 0x821B3898 | 0x822228E8 | 0x82222978 | 0x82222A48 | 0x822287C0 | 0x82222AF8 | 0x3C |
| `Script` | 0x42498680 | 0x820D1DD8 | 0x82305A10 | 0x82222B68 | 0x82222BF8 | 0x82222CC8 | 0x822288E8 | 0x82222D28 | 0x50 |
| `Tdb` | 0x5647C35D | 0x820D1DFC | 0x821B46D0 | 0x82222E30 | 0x82222EC0 | 0x82222F90 | 0x822289F8 | 0x82223040 | 0x18 |
| `TerrainMesh` | 0x7C569307 | 0x820D1E20 | 0x821F36E0 | 0x82223100 | 0x82223190 | 0x82223260 | 0x82228B08 | 0x82223308 | 0x48 |
| `LowResTerrain` | 0x1602815C | 0x820D1E44 | 0x821F2838 | 0x82223400 | 0x82223490 | 0x82223560 | 0x82228C18 | 0x82223610 | 0x250 |
| `MaterialTable` | 0x59B9DF6A | 0x820D1E68 | 0x82223680 | 0x82223690 | 0x82223720 | 0x822237F0 | 0x82228D28 | 0x82223850 | 0x34 |
| `DecalTable` | 0x3B0AABF8 | 0x820D1E8C | 0x821AD728 | 0x82223930 | 0x822239C0 | 0x82223A90 | 0x82228E38 | 0x82223AF0 | 0x50 |
| `Effect` | 0x5608BD5A | 0x820D1EB0 | 0x821E03F8 | 0x82223BE8 | 0x82223C78 | 0x82223D48 | 0x82228F48 | 0x82223DF8 | 0xA0 |
| `VfxTextureDict` (Inferred) | 0xFA46D8A8 | 0x820D1ED4 | 0x821E03D0 | 0x82223EF0 | 0x82223F80 | 0x82224050 | 0x82229058 | 0x822240B0 | 0x20 |
| `MaterialKeyTable` | 0xDE982D61 | 0x820D1EF8 | 0x821AF280 | 0x82224178 | 0x82224208 | 0x822242D8 | 0x82229168 | 0x82224338 | 0x18 |
| `FaceFXActor` | 0x1CF649BB | 0x820D1F1C | 0x8241D6F0 | 0x822243F8 | 0x82224488 | 0x82224558 | 0x82229278 | 0x82224600 | 0xB8 |
| `FaceFXAnimationSet` | 0x665EF13E | 0x820D1F40 | 0x8241D890 | 0x822246C8 | 0x82224758 | 0x82224828 | 0x82229388 | 0x82224888 | 0x38 |
| `StringDb` | 0x39E5E978 | 0x820D1F64 | 0x821B3CD0 | 0x82224950 | 0x822249E0 | 0x82224AB0 | 0x82229498 | 0x82224B10 | 0x44 |
| `Chatter` | 0xFA0B8DBC | 0x820D1F88 | 0x821A9BE8 | 0x82224BF8 | 0x82224C88 | 0x82224D58 | 0x822295A8 | 0x82224DC0 | 0x2C |
| `SoundBank` | 0x9F8BCA10 | 0x820D1FAC | 0x823643F8 | 0x82224E88 | 0x82224F18 | 0x82224FE8 | 0x822296B8 | 0x82225048 | 0x1C |
| `WaveBank` | 0xF753F6D0 | 0x820D1FD0 | 0x82366178 | 0x82225108 | 0x82225198 | 0x82225268 | 0x822297C8 | 0x822252D0 | 0x20 |
| `SoundDb` | 0xE5273C14 | 0x820D1FF4 | 0x82365F18 | 0x82225398 | 0x82225428 | 0x822254F8 | 0x822298D8 | 0x82225560 | 0x1C |
| `MusicMarkers` | 0xE8DF4D87 | 0x820D2018 | 0x82363F48 | 0x82225620 | 0x822256B0 | 0x82225780 | 0x822299E8 | 0x82225828 | 0x1C |
| `MusicTransitions` | 0xC122545A | 0x820D203C | 0x823641A0 | 0x822258E8 | 0x82225978 | 0x82225A48 | 0x82229AF8 | 0x82225AB0 | 0x1C |
| `GuidMap` | 0x140E8728 | 0x820D2060 | 0x821ADDF8 | 0x82225B70 | 0x82225C00 | 0x82225CD0 | 0x82229C08 | 0x82225D38 | 0x18 |
| `Animation` | 0x18166555 | 0x820D2084 | 0x8240E620 | 0x82225DF8 | 0x82225E88 | 0x82225F58 | 0x82229D18 | 0x82226008 | 0x54 |
| `Texture` | 0xF011157A | 0x820D20A8 | 0x822262D0 | 0x822262E0 | 0x82226370 | 0x82226440 | 0x82229E28 | 0x822261C8 | ? |

Slot 0 (deleting destructors): 0x82226B90, 0x82226BD8, 0x82226C20, 0x82226C68, 0x82226CB0, 0x82226CF8, 0x82226D40, 0x82226D88, 0x82226DD0, 0x82226E18, 0x82226E60, 0x82226EA8, 0x82226EF0, 0x82226F38, 0x82226F80, 0x82226FC8, 0x82227010, 0x82227058, 0x822270A0, 0x822270E8, 0x82227130, 0x82227178, 0x822271C0, 0x82227208, 0x82227250, 0x82227298, 0x822272E0, 0x82227328, 0x82227370, 0x822273B8, 0x82227400, 0x82227448, 0x82227490, 0x822274D8, 0x82227520, 0x82227568, 0x822275B0.

Slot 6 ("resource at slot i"): 0x822202C8, 0x822208A0, 0x82222768, 0x82222AB0, 0x82222FF8, 0x822232C0, 0x822235C8, 0x82223DB0, 0x822245B8, 0x822257E0, 0x82225FC0, 0x822264A8.

The registry vtables run from 0x820D1B98 to 0x820D20A8, 0x24 bytes each.

## Compared with the port

- **Game flow.** The port has its own flow (`m2-alpha` `flow.rs`, with
  the load cover in `cover.rs`) and a script-side game state string
  (`Sys.RequestGameState`, `Sys.IsLoadingOrStreaming`). Its provenance
  for the load cover cites the handlers of states 0x6D19FA15 and
  0x53056C27 as `Loading` and `WaitForStreaming`. The 360's New Game path
  goes through `Loading` (a frame count with the resource manager and
  imports idle, no player hold) and `WaitForPlayer`, then
  `WaitForStreaming`. The quiet-tick wait that holds the players belongs
  to state 0x6D19FA15, and it does not run on a New Game (Traced). The
  only code that asks for that state is `Sys.FlushAssets` (0x82345208,
  which queues the hash at 0x83207400). Only two instructions load the
  hash: that native's and the pause check `GameFlow_CheckAutoPause`'s.
  The hash also sits in a 20-entry table of state hashes at 0x82B7CCC8,
  which the network code uses to turn a state into a 5-bit index
  (0x824B2B28) and back (`Net_RideApply`). So at most a co-op client
  would mirror a host that is already in it (Inferred). The Lua native audit counts 0 calls of
  `Sys.FlushAssets` in the shipped scripts. The port's load cover should
  therefore follow `Loading` and `WaitForStreaming`, not the quiet-tick
  count, and the labels in `cover.rs` should be corrected.
- **Registries.** The port keeps resources in Rust maps, keyed the same
  way (name hash and kind). Nothing to port beyond the kind hashes, which
  `m2-assets` already uses.

## Open

- The names of states 0x53056C27, 0x6D19FA15 and 0x38929BF7, and who
  asks for the first and third (most likely
  the scripts, through `Sys.RequestGameState`). 0x6D19FA15 is asked for
  only by `Sys.FlushAssets`.
- The pad check behind `GameFlow_CheckAutoPause` (0x82214FB0).
- The rest of the block: the event-queue families (0x82206330 and its
  siblings for `PgSysContextAction`, `PgSysMeleeCombat` and
  `PgModelStateMachine`), impact effects (0x822089B0), the carry context
  action (0x8222A278, 0x8222A5A8), the building collapse animation
  (0x8222EFC0) and the 60-odd 72-byte destructors at 0x8221F4D8 and
  0x82226680.
