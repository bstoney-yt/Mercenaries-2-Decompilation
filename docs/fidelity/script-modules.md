# Script modules and the Lua binding helpers

[script-host.md](script-host.md) maps the script system object, the
libraries it opens, imports, the frame step and the save text. This page
goes one level down:

- the **script module resource** (resource kind 0x42498680, "Script"):
  its chunks, its load states and its dependencies;
- how the host **calls into** a module (`Init`, `Deinit`, named
  functions) and how calls are queued;
- the **callback** format natives keep (a function plus an args table);
- the small **stack and table helpers** every native uses to read its
  arguments and build its results;
- a few AIPed pieces in the same block.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `shost-2026-12-02`; a few were named on 2026-12-01).

Why this block: 0x82304000-0x8230C000 had 94 uncited functions, and
everything the passers-by and AI ports call from script goes through
these helpers.

## Summary

- Traced: a script asset is a chunk list: `INFO` (name), `INVD` (marks
  it invalid), `BINN` (the bytecode) and `DEPS` (the modules it needs).
- Traced: a module steps through six states, and **cannot pass a state
  until every module in its `DEPS` list has reached it**. `Init` is
  called in state 4, so a module's `Init` always runs after the `Init`
  of everything it depends on.
- Traced: unloading a module calls its `Deinit` first.
- Traced: a callback a native keeps is two registry references: the
  function, and an optional table. When it fires, the table's values are
  unpacked **before** the arguments of that call.
- Traced: the Lua allocator sets the GC counter 0x8313438C to 6 each time
  it hands out a new block. That answers "who sets the counter" from
  script-host.md.
- Traced: `Sys.*` colour arguments are three numbers 0..1, scaled by
  255.001 and packed with alpha 0xFF.

## The module resource (recovered code)

Fields of a module resource:

| Offset | What |
|---|---|
| +0x1C | the dependency list (pointers to other module resources) |
| +0x24 | the bytecode (`BINN`) |
| +0x28 | the dependency count |
| +0x2A, +0x2C | a byte and a short from `INFO` (meaning open) |
| +0x30 | the bytecode size |
| +0x40 | registry reference to the module's environment table |
| +0x44 | high nibble: the load state |

### The chunks

`ScriptModule_ReadChunks` 0x82306778 walks the asset's chunk list
(`ScriptModule_Parse` 0x823066E0 calls it):

| Tag | What it does |
|---|---|
| `INFO` | the module name, then the short at +0x2C and the byte at +0x2A |
| `INVD` | the load fails |
| `BINN` | the bytecode and its size |
| `DEPS` | the names of the modules this one needs; each is looked up and linked as a dependency (`ScriptModule_MarkDep` 0x82305EA8) |

From samples: the port's `m2-assets` `lua.rs` reads `INFO` and `BINN`
only.

### The states

The step routine 0x82306420 moves a module on by one state at a time:

| State | Reached when |
|---|---|
| 1 | the chunks are read |
| 2 | its environment table is made (`Script_MakeModuleEnv`) |
| 3 | its chunk has run in that table (`Script_RunModule`) |
| 4 | its `Init` has been called |
| 5 | done (0x50: what `Script_ImportsIdle` and the import pump wait for) |
| F | failed |

Before each step it checks every dependency: the module waits while any
dependency is behind the state it is about to enter, and fails if one
has failed. So all dependencies' chunks run before this module's chunk,
and all their `Init`s run before its `Init`.

### Imports and unloading

- `ScriptModule_AddImport` 0x82305F88 adds an import to a module: an
  8-byte entry with a reference count, in a list that grows two entries
  at a time. `ScriptModule_DropImport` 0x82306198 drops one;
  `ScriptModule_ReleaseImports` 0x823062A0 releases them all, following
  imports of imports.
- `ScriptModule_MoveLevelRefs` 0x82305A90 moves a module and its
  dependencies between two level-reference slots (3 and 4) of the
  resource manager, using the generation counter 0x83134380 so that a
  module shared by several others is moved once.
- `ScriptModule_Deinit` 0x82305DA0 calls the module's `Deinit` (when it
  has one) and unlinks it from the host's module list (host +0x20).
  `ScriptModule_Unload` 0x82305D00 and `ScriptModule_Release` 0x82305C48
  come after it.
- `Script_ClearModuleGlobal` 0x8230BBF8 walks a module's environment and
  sets to nil the field whose name hashes to the given name.

## Calling into scripts (recovered code)

- `Script_PushModuleEnv` 0x82308C58 pushes a module's environment by
  name hash. `Script_PushReadyModuleEnv` 0x82309440 does the same but
  only once the module is in state 3 or later.
- `Script_CallModuleFn` 0x823094F0 calls a named function of a ready
  module with n arguments; it does nothing when the module or function is
  missing.
- `Script_CallRefFn` 0x823095B8 calls a named function of a table held
  by reference, with no arguments. This is the `Init` / `Deinit` call.
- `Script_CallObjectFn` 0x82309690 calls a named module function with an
  object's number as the first argument.
- `Script_PCall` 0x82309378 is the protected call under all of them.
  When its caller asks for it, and the host is not already running its
  queue (host +0xC3C clear), the call is **not made now**: the function
  and its arguments are moved onto the main state, with their count, and
  the queue count (host +0xC38) goes up. `Script_RunQueuedCalls`
  0x8230A4C0 runs them at the start of the next `Script_Tick`. An error
  pops the message and returns false.
- `Script_LoadBuffer` 0x82309CA0 loads text or bytecode with the chunk
  name `Unknown` when none is given; `Script_RunString` 0x82309E68 loads
  and runs it.

### Callbacks

`ScriptArg_Callback` 0x82308E90 reads a function argument and, when the
next argument is a table, that table too. Both are kept as registry
references, packed as one 64-bit value (function low, table high; -1
when unset). `ScriptArg_CallbackRef` 0x82308D58 is the same reading
through a pushed copy.

`ScriptCallback_Invoke` 0x82309000, given the n arguments of this call
already on the stack:

1. pushes the function, and stops (popping the arguments) if it is no
   longer a function;
2. when there is a table, unpacks its values (`ScriptStack_Unpack`
   0x82309BB8, walking it with `next`) **between the function and this
   call's arguments**;
3. releases both references when asked (a one-shot callback);
4. calls it through `Script_PCall`.

`ScriptCallback_Release` 0x82309188 frees the pair; `ScriptCallback_IsSet`
0x823091F8 tests the function half.

## The stack and table helpers (recovered code)

Natives read arguments with `ScriptArg_*` and push results with
`ScriptRet_*`. Each takes a small handle whose first word is the Lua
state.

| Kind | Helpers |
|---|---|
| Arguments | `ScriptArg_Vec4` 0x82308700 (four numbers), `ScriptArg_Color` 0x82308818, `ScriptArg_Userdata` 0x82308938, `ScriptArg_LightUserdata` 0x823089B8, `ScriptArg_Guid` 0x82308A80, `ScriptArg_GuidOrZero` 0x82308B38 (the number 0 means no object), `ScriptArg_Table` 0x82308B90, `ScriptArg_String64` 0x82308390 (copied into 64 characters), `ScriptArg_StringOrNull` 0x82308430 |
| Results | `ScriptRet_PushVec2` 0x82306F10, `ScriptRet_PushVec4` 0x82306F78, `ScriptRet_PushCFunction` 0x82309D98 |
| References | `ScriptRef_Make` 0x82306FF8, `ScriptRef_Push` 0x823070F8 (optionally releasing), `ScriptRef_TakeFirst` 0x82309250, `ScriptTable_RefFunction` 0x823092B8 |
| Stack | `ScriptStack_Type` 0x82307170, `ScriptStack_Remove` 0x823071D0, `ScriptStack_Pop` 0x82307228, `ScriptStack_Next` 0x82307278 (Inferred), `ScriptStack_IsNil` 0x823072D8, `ScriptStack_IsFunction` 0x82307348, `ScriptStack_IsString` 0x82309DF8, three identical "remove slot 1" stubs 0x82308110 / 0x82308170 / 0x823081D0 |
| Raw table access | `ScriptStack_GetField` 0x82309728, `ScriptStack_GetIndex` 0x82309810, `ScriptStack_SetField` 0x82309898, `ScriptStack_SetIndex` 0x82309980, `ScriptStack_SetTop` 0x823099F8, `ScriptStack_MakeTable` 0x82309B20 (from n key/value pairs), `ScriptStack_Unpack` 0x82309BB8 |
| Table handle (a byte "held by reference", the reference, the state) | `ScriptTable_GetField` 0x823073B8, `ScriptTable_GetIndex` 0x82307428, `ScriptTable_Pop` 0x82307490, `ScriptTable_SetField` 0x823074F0, `ScriptTable_SetIndex` 0x82307588, `ScriptTable_Copy` 0x82307600, `ScriptTable_PushLayer` 0x82308CF0 (Inferred) |
| Typed fields by name | bool 0x82307678, float 0x823076E0, int 0x82307748, string 0x823077B0, name hash 0x82307818, vec3 from a subtable 0x82307880, callback 0x82307990 / 0x823079F8, subtable 0x82307AB8 |
| Typed fields by index | bool 0x82307B20, float 0x82307B88, int 0x82307BF0, string 0x82307C58, name hash 0x82307CC0, guid 0x82307D28, subtable 0x82307D90 |
| Field setters | bool 0x82307DF8, number 0x82307E68, int 0x82307EF8, guid 0x82307F58, light userdata 0x82308030, number by index 0x823080A0 |

**Colours.** `ScriptArg_Color` reads r, g, b (each 0..1), multiplies each
by 255.001, truncates, and packs them as 0xAABBGGRR with alpha 0xFF. A
value of 1.0 gives 255; values above 1 are not clamped before the byte
mask (Inferred: the high bits are masked off for g and b, but r is OR-ed
in unmasked).

**Guids.** A guid argument is userdata (light or full). With
`ScriptArg_GuidOrZero`, a plain number 0 is accepted as "no object".

## Host housekeeping (recovered code)

- `Script_Alloc` 0x82309EE0 is the Lua allocator. A size of 0 frees the
  block; a fresh block (old size 0) comes from the engine heap and **sets
  the GC counter 0x8313438C to 6**; a resize allocates, copies the
  smaller size and frees the old block. So `Script_GcPace` runs on the
  ticks after any new allocation (Inferred: the counter counts down one
  per pace step; the decrement was not read on this page).
- `Script_ResetHost` 0x82309FF0 clears the main-state field (+0x10), the
  128 import slots (0xC00 bytes at +0x28), the request count and the
  event manager pointer, then calls a virtual reset.
- `Script_CancelImports` 0x8230A610 releases every import slot (0x18
  bytes each) and every asset request (0x28 bytes each), with their
  callbacks; `Script_ImportsIdle` 0x8230A760 is true when none is busy and
  the level's script module has reached state 5.
- `Script_Shutdown` 0x8230A170 drops unkept events, shuts the event
  manager down and closes the Lua state.
- `Script_MainState` 0x82309D48 gives a handle on the state at host
  +0x18 with its stack emptied (Inferred: a second state natives run on).
- `Script_RegisterLib` 0x8230B668 builds one native library from a list
  of {name, function} pairs. A function of -1 opens a nested table (size
  counted by `ScriptLib_CountLevel` 0x8230B560, made by `ScriptLib_NewTable`
  0x8230B5D8) and -2 closes it.

## AIPed pieces in this block (recovered code)

- `AIPed_ListNear` 0x823049E0 lists up to 16 peds within 2 m (squared
  distance below 4) of a point, skipping one given ped.
- `AIPed_Unlisten` 0x823051C8 leaves the four message buses
  `AIPed_Listen` joined.
- `AIPed_Dtor` 0x823043E0 and `AIPedLook_StateDtor` 0x82304178 are
  destructors.

## The port today

| What | 360 | Rust (`m2-game` `script.rs`) |
|---|---|---|
| Dependencies | from the `DEPS` chunk, before any chunk runs | from `import` calls while chunks run |
| Order of chunks | all dependencies' chunks first | a chunk runs when first imported, mid-way through its importer |
| `Init` order | after every dependency's `Init` (state gate) | in the order chunks finished, which also puts dependencies first |
| `Deinit` | called when a module unloads | never called |
| `INVD` | the module fails, its importers fail | not read |
| Queued calls | some calls wait for the next tick's queue | only `dynamic_import` callbacks are deferred |
| Callback data | table values unpacked before the call's own arguments | the same for `dynamic_import` (args, then the module) |
| Colours | 255.001 scale, alpha 0xFF | per native |

## Port checklist

1. Read `DEPS` in `m2-assets` `lua.rs` and expose the dependency names.
2. Use them in `script.rs` to run dependencies' chunks before a module's
   chunk, and fail a module whose dependency failed or has `INVD`.
3. Call `Deinit` when a module unloads.
4. Check that every native taking a colour uses the 255.001 scale and
   alpha 0xFF.
5. Check that guid arguments accept 0 where the 360 uses
   `ScriptArg_GuidOrZero`.

## Measurement

Coverage: 91 functions named (tag `shost-2026-12-02`); with the four
host functions named on 2026-12-01 that this page now cites, 86 are new:
6,151 to 6,237 of 38,832 functions (15.8% to 16.1%).

For the port: load every module in vz.wad and shell.wad and record the
order chunks run and `Init`s are called, before and after items 1-2. With
`DEPS` read, every module should run after all the modules it lists.

## Still open

- What the `INFO` byte (+0x2A) and short (+0x2C) mean.
- Which natives pass the "queue" flag to `Script_PCall`.
- Where the GC counter is decremented.
- What the state at host +0x18 is used for.
- What `_SYS._IMPORT` does with its two arguments.
