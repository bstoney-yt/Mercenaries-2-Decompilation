# Goals from Lua tables, event queues and object filters

This page covers the uncited functions of 0x82300000-0x8235FFFF of the
Xbox 360 program (the Lua natives' block). Most of the block was already
cited through [lua-natives.md](lua-natives.md); what was left is:

- how `Ai.Goal` turns a Lua table into an AI goal, kind by kind;
- the script event manager's readers on the engine's event queues;
- the **object filter** expressions that `ObjectFilter.SetFilter` parses;
- smaller AI, squad, HUD-event and sound helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `luablock-2026-12-03`). Goal kinds are listed in
[ai-minds.md](ai-minds.md).

## Summary

- Traced: **goals from Lua tables.** The goal builder (0x8230F920, used
  by `Ai.Goal` and `Ai.DefaultGoal`) reads the table's `Goal` name as a
  hash and calls one reader per name. Each reader fills a goal record
  with its kind and target:

  | `Goal` | Kind | Reads | Reader |
  |---|---|---|---|
  | `follow` | 2 | `Target` (object) | `GoalFromLua_Follow` 0x8230DDA8 |
  | `face` | 4 | `Target` (position or object), `Position` | `GoalFromLua_Face` 0x8230E3A0 |
  | `observe` | 0xE | `Target` (object) | `GoalFromLua_Observe` 0x8230E5D8 |
  | `speak` | 0x13 | `Target` (object or position) | `GoalFromLua_Kind13` 0x8230F400 |
  | `attack` | 0x15 | `Location` or `Target` | `GoalFromLua_Attack` 0x8230E848 |
  | `movewithinboundary` | 0x19 | `Target` (position), `Radius`, `Style` | `GoalFromLua_MoveWithinBoundary` 0x8230E1D8 |
  | `pickup` | 0x1B | `Target` (object) | `GoalFromLua_Pickup` 0x8230E0A8 |
  | `enter` | 0x1C | `Target` (object), and a seat role | `GoalFromLua_Enter` 0x8230EA20 |
  | `changefeeling` | 0x1F | `Target`, `Feeling` (0 when absent) | `GoalFromLua_ChangeFeeling` 0x8230F610 |
  | `moveto` | 0x20 | `Location` or `Target` | `GoalFromLua_MoveTo` 0x8230DED0 |
  | (hash 0x1148CC88) | 0x20 | `Target` (object) | `GoalFromLua_MoveToObject` 0x8230F198 |
  | `movetopos` | 0x20 | `Target` (position) | `GoalFromLua_MoveToPos` 0x8230F2C0 |
  | (hash 0xD70A4682) | 0x21 | `Target` or `Location` | `GoalFromLua_Kind21` 0x8230EFA8 |

  The names were matched by hashing (FNV-1a, lower case); two hashes
  stay Open. The builder also checks `pathmove`, `patrol`, `guard`,
  `idle`, `exit`, `stop` and `movetovehicle`, read by functions cited
  before.
- Traced (2026-12-15): **what the orders do**, ported in
  `m2_game::ai_order` (reading them) and `crates/m2-alpha/src/orders.rs`
  (carrying them out):

  | `Goal` | Task | Done | Fails |
  |---|---|---|---|
  | `enter` | `HumanUse` | in a seat its `Role` allows | no free seat, no way there, the vehicle wrecked or gone |
  | `exit` | `HumanExit` 0x822B2CF8 | out | still in after 5.0 s |
  | `stop` | `HumanStop`, `CarStop`, `TankStop`, `BoatStop` | under 1.45 m/s | in a helicopter (no such task) |
  | `face` | `HumanTurn` | within 0.05 rad | seated |
  | `speak` | `HumanConverse` | 30 s on (0x820BB1F8) | seated |
  | `attack` | the attack tasks | the target dead (inferred) | |
  | `helitakeoff` | `HeliTakeoff` 0x822AF2F8 | 10 m up | |
  | `movewithinboundary` | none: the planner's switch 0x822DC468 has no case for kind 0x19 | never | at once |

  A goal without its target is not built: the AI keeps the goals it had.
  `movetopos` reads only `Target` as a position, so `MrxApcDrop`'s, which
  gives a `Location`, is never built.
- Traced (2026-12-15): **the goal queue** (`m2_game::goal_queue`). Each AI
  holds up to 16 scripted goals and works on the front one. Entries are
  0x48 bytes from mind+0x2A0: the id, the goal's 0x38 bytes at +4 and the
  callback at +0x40; the count is at +0x480 and the last id at +0x484.

  | Step | Code | What happens |
  |---|---|---|
  | Give | 0x822CEF18 | to the end, ids from 1; -1 with 16 there |
  | Refuse | 0x822D0258 | kinds 2, 5, 7, 8, 0xB, 0xD, 0x12, 0x16, 0x19 and 0x20 while anchored within 0.0001 m (0x822D66A8): callback 0, id 0 |
  | End | 0x822D05C8 → 0x822CF1A0 | done 1, else 0; the callback is put off, the goal leaves, the next is planned |
  | No plan | 0x822D0860 | as a failure |
  | `Force` | 0x822CEE48 | the queue is emptied unheard, ids from 1 again |
  | `RemoveGoal` | 0x822F9188 → 0x822CF020 | 0 empties it; an id takes that one, unheard |

  The front goal runs while its priority is no lower than that of the AI's
  own (0x822B1780). `Idle` (kind 0x11) is never done, except a
  helicopter's, once a deployment from it is over (0x822AF0E0); the scripts
  take theirs back by its id. `HumanRun`, `HumanWalk` and `HumanUse` all
  find their way through 0x822BF7A8.
- Traced: **the script event manager's queue readers** (`EvMgr_Init`
  0x8234A020, `EvMgr_Shutdown` 0x8234A460). The manager reads 16 queues.
  Five of them have their reader functions here, each with a read, a
  remove-reader and a compact step, and 8 readers per queue (a byte of
  reader bits per event, as in
  [ui-renderer-and-event-readers.md](ui-renderer-and-event-readers.md)):
  0x83207588, 0x8322CF20, 0x83232D10 (also read by the sound events),
  0x832347E8 and the `Event.Post` queue 0x83650940.
- Traced: **object filters** (`ObjectFilter_FromLua` 0x823590B0,
  `ObjectFilter_ParseExpr` 0x8235A378). A filter is a text expression:
  terms joined by `&&` and `||`, grouped with brackets, negated with `!`,
  and compared with `=` (or `==`), `!=`, `<`, `>`, `<=` and `>=`, on whole
  numbers (`ObjectFilter_CompareInt` 0x8235A998) or decimals
  (`ObjectFilter_CompareFloat` 0x8235ACC8). Terms are trimmed of spaces
  and kept as tokens (`ObjectFilter_AddToken` 0x8235A298); an object's
  components are matched against them (`ObjectFilter_MatchComponents`
  0x8235A600, store 0x83653C4C).
- Traced: **panic points** (`AIPed_NearestPanicPoint` 0x82300648, from
  `AIPed_PickPanicSet`): the nearest point of the list at 0x82F14380
  within **30 m**.
- Traced: **sound message translator** (`SoundMsgTranslator_Subscribe`
  0x8235F670): the sound system subscribes to several event queues, the
  death and impact queues among them, as `PgSoundMessageTranslator`.
- The port: `m2-engine` reads goals from scripts by name (`Ai.Goal`); the
  object filter is implemented (`ObjectFilter.SetFilter`, see
  [lua-natives.md](lua-natives.md)). Not checked here: whether every
  goal name above is accepted, and whether filters accept `<=`, `>=` and
  bracketed groups.

## The rest (recovered code)

- AI state classes: 13 deleting destructors (vtables 0x820D3548-0x820D3818),
  two debug value printers (`" %.1f"`), `AiState_CollectNearbyObjects`
  0x82301DB8, and two scorers that answer 1 when the state's
  `LivingWorldObject` is off and 0 when it is on (0x82302430, 0x823025F8).
- Squads (from `Ai.Squad`): `Squad_LayoutSlots` 0x823142D0 and
  `Squad_PlaceMembers` 0x82314528 (Open: the layout rule).
- `FastCollect_TableForKind` 0x823346E8 gives the object table for each
  kind that `Pg.FastCollect*` asks for.
- `Cylinder_CoverFraction` 0x82331AA8: how much of a circle lies inside a
  cylinder's radius, within its height range.
- 17 HUD event deleting destructors (vtables 0x820D9748-0x820D9888).
- Sound system set-up helpers (`SoundSys_Init*` 0x8235B000-0x8235B918):
  12 channel records of 0x119C bytes and a 64-entry table.

## The port today

| What | 360 | Rust |
|---|---|---|
| `Ai.Goal` names | 20 names, 13 readers here | by name, not checked against this list |
| Object filter syntax | `&&`, `\|\|`, `!`, brackets, six comparisons | implemented; operators not checked |
| Panic point | nearest within 30 m | not checked |

## Port checklist

1. Check that `Ai.Goal` accepts `observe`, `face`, `pickup`,
   `movetopos`, `movewithinboundary` (with `Radius` and `Style`) and
   `changefeeling` (with `Feeling`, 0 when absent).
2. Check that object filters accept brackets, `!`, `<=` and `>=`.

## Measurement

Coverage: 99 functions newly cited (all named, tag `luablock-2026-12-03`):
9,311 to 9,410 of 38,832 functions (23.98% to 24.23%). Every function of
0x82300000-0x8235FFFF is now cited.

For the port: run a script goal `{ Goal = "observe", Target = player }`
and check the soldier gets goal kind 0xE (360: `GoalFromLua_Observe`).

## Still open

- The goal names for hashes 0x1148CC88 and
  0xD70A4682 (kind 0x21).
- The squad layout rule.
- What queues 0x83207588, 0x8322CF20, 0x83232D10 and 0x832347E8 carry.

## Every function (address and name)

0x82300648 `AIPed_NearestPanicPoint`, 0x82300B58 `AiState3548_DeletingDtor`, 0x82300BA8 `AIPed_PanicRoadTimer`, 0x82301140 `AiState35B0_DeletingDtor`, 0x82301888 `AiStateGroup35E8_DeletingDtor`, 0x82301930 `AiState_DebugValue70`, 0x82301D68 `AiState3628_DeletingDtor`, 0x82301DB8 `AiState_CollectNearbyObjects`, 0x823020B8 `AiState_DebugTimeLeft`, 0x82302430 `AiState_LivingWorldOffScoreA`, 0x823025F8 `AiState_LivingWorldOffScoreB`, 0x823027A8 `AiStateGroup3660_DeletingDtor`, 0x82302808 `AiState36A0_DeletingDtor`, 0x82302858 `AiState36D4_DeletingDtor`, 0x82302A38 `AiState3708_DeletingDtor`, 0x82302CD0 `AiState373C_DeletingDtor`, 0x82303468 `AiState3770_DeletingDtor`, 0x82303610 `AiState37A4_DeletingDtor`, 0x82303A10 `AiStateGroup37D8_DeletingDtor`, 0x82303D60 `AiStateGroup3818_DeletingDtor`, 0x8230CBC0 `ScriptTable_GetSpawnerStateIndex`, 0x8230DDA8 `GoalFromLua_Follow`, 0x8230DED0 `GoalFromLua_MoveTo`, 0x8230E0A8 `GoalFromLua_Pickup`, 0x8230E1D8 `GoalFromLua_MoveWithinBoundary`, 0x8230E3A0 `GoalFromLua_Face`, 0x8230E5D8 `GoalFromLua_Observe`, 0x8230E848 `GoalFromLua_Attack`, 0x8230EA20 `GoalFromLua_Enter`, 0x8230EFA8 `GoalFromLua_Kind21`, 0x8230F198 `GoalFromLua_MoveToObject`, 0x8230F2C0 `GoalFromLua_MoveToPos`, 0x8230F400 `GoalFromLua_Kind13`, 0x8230F610 `GoalFromLua_ChangeFeeling`, 0x823142D0 `Squad_LayoutSlots`, 0x82314528 `Squad_PlaceMembers`, 0x82314A28 `PtrList_PushBack`, 0x82331AA8 `Cylinder_CoverFraction`, 0x82331BC8 `HumanJob80A0_DeletingDtor`, 0x823346E8 `FastCollect_TableForKind`, 0x8234A020 `EvMgr_Init`, 0x8234A460 `EvMgr_Shutdown`, 0x8234B988 `Queue83207588_Read`, 0x8234BAF8 `Queue83207588_RemoveReader`, 0x8234BBD8 `Queue8322CF20_Read`, 0x8234BD48 `Queue8322CF20_RemoveReader`, 0x8234BE28 `Queue83232D10_Read`, 0x8234BF90 `Queue83232D10_RemoveReader`, 0x8234C070 `Queue832347E8_Read`, 0x8234C1C8 `Queue832347E8_RemoveReader`, 0x8234C2A8 `EvPost_Read`, 0x8234C400 `EvPost_RemoveReader`, 0x8234C4E0 `Queue83207588_Compact`, 0x8234C568 `Queue8322CF20_Compact`, 0x8234C600 `Queue83232D10_Compact`, 0x8234C688 `Queue832347E8_Compact`, 0x8234C710 `EvPost_Compact`, 0x8234C790 `HudEvent9748_DeletingDtor`, 0x8234CD20 `HudEvent975C_DeletingDtor`, 0x8234CE68 `HudEvent9770_DeletingDtor`, 0x8234D6D0 `HudEvent9784_DeletingDtor`, 0x8234DAC0 `HudEvent9798_DeletingDtor`, 0x8234DE78 `HudEvent97AC_DeletingDtor`, 0x8234E8E8 `HudEvent97C0_DeletingDtor`, 0x8234EBF8 `HudEvent97D4_DeletingDtor`, 0x8234EDC0 `HudEvent97E8_DeletingDtor`, 0x8234EED8 `HudEvent97FC_DeletingDtor`, 0x8234F168 `CameraParams_Copy`, 0x8234F890 `HudEvent9810_DeletingDtor`, 0x8234FA10 `HudEvent9824_DeletingDtor`, 0x8234FB90 `HudEvent9838_DeletingDtor`, 0x82350000 `HudEvent984C_DeletingDtor`, 0x823503F0 `HudEvent9860_DeletingDtor`, 0x82350800 `HudEvent9874_DeletingDtor`, 0x82350B38 `HudEvent9888_DeletingDtor`, 0x82358F48 `Text_SkipSpace`, 0x82358FA8 `Text_TrimCopy`, 0x823590B0 `ObjectFilter_FromLua`, 0x8235A298 `ObjectFilter_AddToken`, 0x8235A378 `ObjectFilter_ParseExpr`, 0x8235A600 `ObjectFilter_MatchComponents`, 0x8235A798 `ObjectFilter_EvalTokens`, 0x8235A998 `ObjectFilter_CompareInt`, 0x8235ACC8 `ObjectFilter_CompareFloat`, 0x8235B000 `SoundSys_InitPairsB000`, 0x8235B0E8 `SoundObj9C38_DeletingDtorA`, 0x8235B130 `SoundObj9C6C_DeletingDtor`, 0x8235B180 `SoundObj9C38_DeletingDtorB`, 0x8235B1C8 `SoundSys_InitRecB1C8`, 0x8235B370 `SoundSys_InitRecB370`, 0x8235B3E0 `SoundSys_InitChannels`, 0x8235B4F0 `SoundSys_InitTable64`, 0x8235B5D8 `SoundSys_InitRecB5D8`, 0x8235B6C8 `SoundSys_InitRecB6C8`, 0x8235B7A8 `SoundSys_InitRecB7A8`, 0x8235B918 `SoundSys_InitRecB918`, 0x8235BA28 `Atmo9C1C_DeletingDtor`, 0x8235F670 `SoundMsgTranslator_Subscribe`, 0x8235F968 `SoundMsgTranslator_Unsubscribe`.
