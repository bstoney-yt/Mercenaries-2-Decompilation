# Melee events, model state machines and their plumbing

This page covers the uncited functions of 0x82220000-0x8222FFFF of the
Xbox 360 program:

- the **melee combat system's** event wiring (`PgSysMeleeCombat`);
- the **model state machine** resource (`PgModelStateMachine`): how it is
  loaded from chunks and the small script machine its states run;
- the shared plumbing around them: event queues, owned arrays, object
  pools and the cooldown id table the chatter manager uses.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `meleesm-2026-12-02`). Most of this block is plumbing:
62 of its 93 functions are destructors, queue templates and array
helpers.

## Summary

- Traced: the melee system subscribes to four queues
  (`MeleeCombat_Subscribe` 0x8222A140: 0x83209A20, 0x83226AE8,
  0x832266D0, 0x8323F3C8) and leaves them again
  (`MeleeCombat_Unsubscribe` 0x8222A208).
- Traced: on one agent event (`MeleeCombat_OnAgentEvent` 0x8222A4D8,
  queue 0x83226AE8, event key 0x35365D24 / 0xB4DA003B) the melee system
  finds the agent's mind and clears its byte +0x7CC, unless a check
  (0x82467B70) says otherwise. Open: what +0x7CC is (Inferred: a "busy in
  melee" flag).
- Traced: a model state machine resource (`SmResource_Load` 0x8222CC90)
  is read from tagged chunks **INFO, NODE, STAT, SWIT, EXEC and CHDR**
  (states, switches between them, and their scripts). Its size is worked
  out first (`SmResource_ComputeSize` 0x8222E3B0: 52 bytes of header
  plus per-node and per-state records).
- Traced: state scripts are **a tiny stack machine** (`SmScript_Run`
  0x8222ED78). Op 1 pushes a value, op 2 calls a named operation
  (looked up by hash in a table of up to 64), op 3 ends the script once
  the stack is empty. Operations read their arguments off the stack:
  - `SmScriptOp_Clamp01` 0x8222F748 holds a value to 0..1 before passing
    it on;
  - `SmScriptOp_SpawnTemplate` 0x8222FE90 spawns a named template at the
    object's place and wakes it from hibernation at once;
  - `SmScriptOp_Event` 0x8222EED0 sends event 0xCDE0B80F through store
    0x83655510.
- Traced: `SmResource_SetupBoneMask` 0x8222CB98 sets which bones a state
  machine drives (the bone subtree mask also used by ragdolls).
- Traced: `SmResource_RequestVariant` 0x8222D618 asks for resource
  0xCE6C6125 / 0x207359C7 and picks two values for an object from
  stores 0x83653844 and 0x83654C38 / 0x83654C50 (Open: which).
- Traced: `CooldownTable_Init` 0x822276C8 builds the table behind the
  chatter cooldowns of [chatter-manager.md](chatter-manager.md): a free
  list of **256 ids**, handed out from 0 upwards.
- Traced: `SmallPool_InitFreeList` 0x822260E0 threads a pool of **5,120
  records of 0xE0 bytes** (1,024 groups of 5) on a free list.
- The port: it has no data-driven model state machines and no script
  stack machine; its animation states are fixed in Rust.

## Model state machines (recovered code)

- `ModelSm_RegisterQueue` 0x8222C930 registers queue 0x83232DB0 under
  the name `PgModelStateMachine`; `ModelSm_Subscribe` 0x8222C868 and
  `ModelSm_Unsubscribe` 0x8222C968 join and leave it.
- `ModelSm_TimeScale` 0x8222C810 returns a global (0x83134538) the
  machines read (Inferred: a time scale).
- `SmBlend_Init` 0x8222C6E8 clears a block of eight float pairs, each
  with mode 2 (Open: what mode 2 is).
- `SmResource_DeletingDtor` 0x8222CB20 frees the four arrays the loader
  made.
- `Object_PartsBoundsCentre` 0x8222F580 gives the centre of an object's
  bounds over its physics parts (used to place things on it).

## Plumbing (recovered code)

- Event queue templates for three queues: `EventQueue_Post_*`,
  `EventQueue_PostGrow_*` (doubles the store when full),
  `EventQueue_Head_*` and `EventQueue_Flush_*` for 0x83209A20,
  0x832266D0 and 0x8323F3C8. `EventQueue_Compact_83207400` 0x82227648
  compacts another.
- Owned arrays (`OwnedArray_Alloc` 0x8222C540, `_Copy`, `_Free`,
  `_SetAt`, `PairArray_At`) and owned pointers (`OwnedPtr_Set`/`_Get`).
- `ChunkArray_ElementAt` 0x82227778: an array kept in power-of-two
  chunks, element = chunk[i >> shift] + (i & (chunk size - 1)) x stride.
- `MeleeSys_CountLive` 0x82229FC0: three counters plus every list entry
  not flagged 0x80 or 0x40 at +0x36.
- `Object_AllocE18` 0x822264F0 makes a 0xE18-byte object.
- Twenty-one deleting destructors (`EventHandler_DeletingDtor_*`,
  `MeleeHandler_*`, `SmHandler_*`) and `ResRegPair_ClearA/B`.

## The port today

| What | 360 | Rust |
|---|---|---|
| Model state machines | loaded from INFO/NODE/STAT/SWIT/EXEC/CHDR chunks | fixed in code |
| State scripts | stack machine: push, call by hash, end | none |
| Spawn from a state | template spawned at the object, woken at once | not modelled |
| Chatter cooldown ids | 256 | see chatter port |

## Port checklist

1. Parse the model state machine chunks (INFO, NODE, STAT, SWIT, EXEC,
   CHDR) in `m2-assets`, so states and switches come from the data.
2. Run state scripts as a stack machine: op 1 push, op 2 call an
   operation by name hash, op 3 end once the stack is empty.
3. Clamp values passed through the clamp operation to 0..1; wake
   templates spawned by a state at once.
4. Cap chatter cooldown ids at 256.

## Measurement

Coverage: 70 functions newly cited (all named, tag `meleesm-2026-12-02`;
the block's other 23, the `ResReg*` and `CompTable_RecordSize_*`
entries, were cited earlier): 7,335 to 7,405 of 38,832 functions
(18.89% to 19.07%).

For the port: count the model state machine resources in `vz.wad` that
parse with all six chunk kinds (360: all of them; port today: 0).

## Still open

- What the melee agent event 0x35365D24 / 0xB4DA003B is and what mind
  byte +0x7CC means.
- The full list of script operations and their hashes.
- What `SmResource_RequestVariant` picks, and what `SmBlend_Init`'s
  mode 2 is.
