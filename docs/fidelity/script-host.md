# Script host: libraries, modules, imports and the save text

This page covers how the 360 program sets up and runs the game's Lua scripts. It covers:

- which globals the scripts see;
- how modules get their environment;
- how scripts are imported and assets requested while the game runs;
- how the garbage collector is paced;
- how the scripts' save data is written out as text.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced.
Evidence labels are from [README.md](README.md). Names in `code font` are
the names now given to these functions in the project's Ghidra database
(2026-12-01).

The event system the scripts wait on has its own page,
[script-events.md](script-events.md); module loading and the helpers
natives use are in [script-modules.md](script-modules.md). The port's versions are `m2-game`
`script.rs`, `library.rs` and `savedata.rs`.

## The script system (recovered code)

One object at 0x82BD1510 (0xC70 bytes or more) holds the script system:

| Offset | What |
|---|---|
| +0x10 | the Lua state |
| +0x14 | the stack helper the natives use |
| +0x1C | the event manager |
| +0x20 | script resources still loading |
| +0x28 | 128 import slots |
| +0xC28 / +0xC2C | the asset requests |
| +0xC30 | a module-run counter |
| +0xC34 | the smoothed memory use |
| +0xC42 | started |

`Script_InitEventMgr` 0x8230A058 sets it up in this order:

1. It creates the state.
2. It clears the import slots.
3. It makes room for 16 asset requests.
4. It opens the libraries (`Script_OpenLibs`).
5. It creates the event manager.
6. It runs a full garbage collection.

## Globals the scripts see (recovered code)

`Script_OpenLibs` 0x8230B3B0 does three things:

1. It opens three of Lua's standard libraries (0x827E3518, 0x827E4110,
   0x827E6440).
2. It sets four globals to **nil**: `coroutine`, `assert`, `dofile` and
   `loadfile`.
3. It registers the native libraries from the table at 0x82DE8680.

Each entry in that table has a name, a function list and an optional
line of Lua that runs after it is registered:

| Library | Lua run after it |
|---|---|
| `_SYS`, `Sys` | `_tostring = tostring; tostring = Sys.ToStringL; help = Sys...` |
| `Pg` (inferred: the name is too short for the dump to show) | `GetGuidByName = Pg.GetGuidByName; GetAllGuidsByName = Pg.Get...` |
| `Debug` | `ASSERT = Debug.Assert; print = Debug.Printf` |
| `_GuiInternal` | `_GuiInternal.nVersion = 2` |
| `ObjectFilter` | `_OFMETATABLE = { __gc = ObjectFilter._GC, __index = ObjectFi...` |
| `math` | `Math = math` |

The other entries register their functions only. They are:

- `Object`, `Player`, `Event`, `Human`, `Vehicle`, `Airstrike`, `Gui`;
- `Graphics`, `Sound`, `Net`, `Camera`, `Junk`, `ObjectState`, `Movie`;
- `Animation`, `Weapon`, `String`, `Table`, `Report`, `Disguise`,
  `FactionZone`.

No script in vz.wad calls `coroutine.*`, `assert` or `dofile` directly. A
`wad calls` check found 0 call sites for each one. `ASSERT`, as a
control, has 27.

## Modules (recovered code)

Each module runs in its own environment table:

- `Script_MakeModuleEnv` 0x8230B7E0 takes `_MODULES[name]`, or makes it
  if it doesn't exist.
- It sets that table's `_THIS` to the table itself.
- It gives the table the metatable `_MODULESMETATABLE`.
- `Script_RunModule` 0x8230BA20 runs the chunk in that table.
- `Script_UnloadModule` 0x8230BB08 clears `_MODULES[name]` and the table's
  `_THIS`.

## Imports and asset requests (recovered code)

`Script_PumpResources` 0x8230B2E0 runs every frame. It does three things:

1. It steps the script resources still loading.
2. It runs `Script_PumpImports` 0x8230A838. Import slots whose script has
   loaded (resource state 0x50) are passed to `_SYS._IMPORT`, and the
   requester's callback gets the module. A failed script (state 0xF0)
   gives the callback nil.
3. It runs `Script_PollAssetRequests` 0x8230B028. Each finished asset
   request's callback is called with whether the asset loaded.

`Script_RequestAsset` 0x8230AD60 files a request in one of four modes:

| Mode | What it does |
|---|---|
| 0 | read the asset at its coarsest level (3) |
| 1 | the same through another request path (0x82846D48) |
| 2 | only if the asset is already resident |
| 4 | resident and flagged |

A second request for the same asset in a different mode ends the first
one, whose callback gets false. The array starts with room for 16
requests. `Sys.SetAssetRequestMax` resizes it
(`Script_ResizeAssetRequests` 0x8230AA70), but it won't shrink below the
requests in use.

## The frame step (recovered code)

`Script_Tick` 0x8230A1E8, from the frame update 0x8221E340, runs these in
order:

1. The queued script calls (`Script_RunQueuedCalls` 0x8230A4C0).
2. The pending `ResetSingleton`, `SaveComplete`,
   `ClientRestorePreSaveCash` and `Autosave` calls.
3. `Script_PumpResources`.
4. The event manager's update.
5. `Script_GcPace`, while the counter 0x8313438C is above 0.

**Garbage collection** (`Script_GcPace` 0x8230A3D0):

- It keeps a smoothed memory use: avg = 0.9 x avg + 0.1 x the Lua
  memory count (KB).
- Each run makes one incremental step of size 25 + 75 x
  max(0, (count - avg) / avg).
- It also runs after every third module run, when the counter is above 0.
- The Lua allocator sets the counter to 6 on every new block
  ([script-modules.md](script-modules.md)).

## The save text (recovered code)

`SaveData_Write` 0x8230BF60 calls the bootstrap's `SaveSingleton` and
writes the table it returns as Lua text. `SaveData_Pack` 0x8230C4A8 then
compresses that text into the save record (already ported; see
`m2-game` `profile.rs`).

The text is written like this:

- **Layout:** the outermost table opens with `{` and a newline. Each entry
  is written as `[key] = value` followed by `,` and a newline. A table
  value opens the same way and closes with `},` and a newline. The
  outermost table closes with `}` and a newline.
- **Allowed keys** (`SaveData_CanWrite` 0x8230BD40): a guid (light
  userdata), a number or a string.
- **Allowed values:** any allowed key type, plus a boolean or a table.
- **Other entries** (functions, nil, boolean keys) are left out.
- **Each value** (`SaveData_WriteValue` 0x8230BDD0) is written as:

| Value | Written as |
|---|---|
| boolean | `true` / `false` |
| guid | `Sys.StringToGuid( '0x%p' )` |
| number | C `%f`: six decimals, so 0.1234567 is saved as `0.123457` and 1e-7 as `0.000000` |
| string | between double quotes, **not escaped** |

The text buffer is 0x18000 bytes (96 KiB) before compression.

## The port today

| What | 360 | Rust (`m2-game`) |
|---|---|---|
| `coroutine`, `assert`, `dofile`, `loadfile` | nil | present (`script.rs` wraps `coroutine.resume` and `wrap`) |
| Number format in the save text | `%f` (six decimals) | `%.17g` (exact) |
| Strings in the save text | in quotes, not escaped | `%q` (escaped) |
| Guids in the save text | `Sys.StringToGuid( '0x%p' )` | `Sys.StringToGuid("0x...")` |
| Boolean keys in the save text | left out | written |
| Layout | one entry per line, `[k] = v,` | one line, `[k]=v,` |
| GC pacing | step 25 + 75 x growth while the counter is set | mlua's default |

Reading a save back gives the same values either way, apart from two
differences:

- **Number precision.** A script value with more than six decimals
  comes back rounded on the 360 and exact in the port.
- **Boolean keys.** They are dropped on the 360 and kept in the port.

To match the 360, the save writer would use `%f` and the 360's key rules.
The globals the 360 removes would be set to nil once the port's own
helpers stop needing them.

## Still open

- Which three standard libraries are opened (0x827E3518, 0x827E4110,
  0x827E6440): likely base, string and table, given which globals the
  scripts use. That is inferred.
- Where the GC counter 0x8313438C counts down (the allocator 0x82309EE0
  sets it to 6).
- What `_SYS._IMPORT` does with its two arguments. The script modules'
  load steps (0x82306420, 0x82306B70) are in
  [script-modules.md](script-modules.md).
