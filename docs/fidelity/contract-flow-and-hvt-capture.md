# Contract flow and HVT capture

Round 82 (2026-12-03). This page answers two questions about the Xbox 360
program and its scripts:

- how a contract starts, pays out, fails and is retried;
- how a high-value target (HVT) is knocked down, subdued, carried and
  loaded into the extraction helicopter, and what a capture pays against
  a kill.

Addresses are in the Xbox 360 program (base 0x82000000). Script modules
are named by their module name; their listings stay local. Everything is
described in our own words; no decompiler output or script bytecode is
reproduced. Evidence labels are from [README.md](README.md). Names in
`code font` are the names now given to these functions in the project's
Ghidra database (tag `r82`). [contracts.md](contracts.md) has the engine's
side of a contract's start and end; this page adds the scripts' flow and
the capture.

## Summary

- **The contract flow is all script.** `MrxTaskContract` starts, pays,
  fails and retries a contract. Every native it calls is ported, and the
  port runs the script as it is. From samples (the script listings).
  Nothing to port beyond a check.
- **A kill pays half.** The verify objective (`MrxTaskJobVerifySet`) turns
  on `MrxRewardData`'s cash halving for a killed HVT while its reward is
  paid, and off again after. A capture pays the full `nCash`. A fixed
  `nCashOverride` is never halved. From samples. The port gets this from
  the scripts.
- **No struggle minigame.** The capture has no button test. Knock the HVT
  down, take the `Subdue` prompt while she lies (`KnockedDown` `Idle`),
  and both play the paired `Subdue` action. Traced.
- **The engine acts on the prompts by their text.** A scripted prompt's
  text hash picks the engine's handler: `[ContextAction.Subdue]` starts a
  subdue, `[ContextAction.Carry]` a carry. Traced. **Gap:** the port's
  subdue and carry are timed by invented seconds and an invented shoulder
  pose.
- **Loading the prisoner is a prompt of the player's own.** While she
  carries someone and faces a vehicle entrance with a free seat, the
  player's prompt kind 18 (`StowHvt`) is offered. Traced. **Gap:** the
  port loads the prisoner within an invented `LOAD_REACH` of the
  helicopter, with no prompt.

## How a contract runs (`MrxTaskContract`)

From samples, unless marked.

**Start.**

1. A wager turns saving off.
2. The play state becomes "mission", and the retry places are saved.
3. Contract music plays for the faction (Allied, China, Guerrilla, Oil,
   PMC or Venezuela).
4. The hero is healed to full, and a checkpoint (`_Checkpoint`) is taken.
5. The contract's faction is set to change its mood on hostility.
6. `Ai.SetInfractionMultiplier(faction, 0.2)`: offences against the
   employer count a fifth while the contract runs. It is set back to 1
   when the contract ends.
7. `Pg.ContractActivated` keeps the contract's name (see
   [contracts.md](contracts.md)), and the parking lot marks her last
   vehicle.

**Complete.**

- The kind is "mission", "wager" or "contract".
- The fee is `_nContractReward`, or `tRewards.nCash` when that is not
  set.
- Two bonuses (`_nBonus1`, `_nBonus2`) come from `SetContractReward` and
  `SetPlayer1Bonus`/`SetPlayer2Bonus`, which the mission scripts call for
  their bonus objectives.
- The fanfare lists ContractFee, Bonus and Total.
- The cash paid is `nCashOverride` = fee + bonus 1 (fee + bonus 2 for the
  second player).
- A wager pays its winnings (`tRewards.nWagered`).
- The players are invincible while the fanfare shows.

**Cancel and fail.**

- Cancel runs the end sequence and `Pg.ContractCancelled`.
- Fail shows a fanfare with a random line from `Generic.Failures` (002,
  003, 005, 009 or 011).
- Retry is offered unless the contract is a wager with no starter.

**Retry.**

- With retry: the retry count goes up, the marked layers are processed
  (`MrxLayerManager.ProcessMarkedLayers`), and `Pg.LoadGame("retry")`
  loads the save taken at the start. The port has this (`api.rs`
  `RETRY`).
- Without retry: the parent task is cancelled. When no hero is alive, she
  died (at a boundary too), or a MedEvac cancelled it, she is moved to the
  sickbay. Then the retry places are cleared.

## What a reward pays (`MrxRewardData`)

From samples.

- `DispenseRewards` pays `nCashOverride` when the reward has one (and
  clears it). Otherwise it pays `nCash`, halved while
  `EnableCashRewardHalving` is on. The cash goes to `MrxPmc.AddCashQty`,
  labelled `[Generic.Contracts]` for a contract mission.
- The verify objective's target-done handler (`MrxTaskJobVerifySet`):
  - takes a target's staging layer away and adds its verified layer;
  - shows the fanfare `hvtcapture`, or `hvtkill` for a kill;
  - for a kill only, turns halving on, pays the target
    (`_TargetComplete`), and turns halving off.
- So an HVT's bounty is paid in full for a capture and half for a kill.
  The amounts are the job data's `nCash` (From samples).
- `MrxVerifyManager` keeps each target's status ("alive", "captured" or
  "killed") and the counts per faction. It also checks two achievements.

## How an HVT is taken (`MrxTaskObjectiveVerify`)

From samples, unless marked.

1. **Near.** Within 10 m the player hears the target's near line.
2. **Down.** The objective waits for the target to reach `KnockedDown`
   `Idle`. Any knockdown counts, such as a melee bash.
3. **Subdue prompt.** On the target it offers `[ContextAction.Subdue]`
   (reach 2 m) and shows a tutorial line. It then waits for the target to
   reach `Subdued` `Idle`. If she gets up first (`KnockedDown` to
   `Upright`), the prompt goes.
4. **Subdued.** The prompt is taken away. Each player gets an infraction
   of 5 with the target's faction. A faction taunt plays.
   - A German build skips the carry and counts the target as extracted at
     once.
   - Otherwise `[ContextAction.Carry]` is offered (reach 2 m). The target
     is labelled `Prisoner`. The extraction helicopter is added as a free
     support (`Extraction_AL`, `_CH`, `_GR`, `_OC`, `_PMC` or `_PR` by
     faction). The objective waits for the target to sit in a seat of a
     vehicle labelled `ExtractionHelicopter`.
5. **Captured.** Once she is seated:
   - `MrxVerifyManager` marks her "captured";
   - the objective part completes;
   - she fades out over 0.25 s;
   - the helicopter is sent home.
6. **Killed.** A dead target offers `[ContextAction.Verify]`. Taking it
   plays the `VerifyCamera` action with a camera in the left hand, and
   the target counts as "killed".
7. **Support.** The extraction support is taken away when the player is
   over 150 m from the HVT. It comes back within 140 m.

## What the engine does with the prompts

Traced.

**Adding a prompt.** `Pg.AddContextAction` (0x823381E8) reads the
object, the text, a reach (2 m when not given) and some optional values.
`ContextAction_Add` 0x82207178 stores them in the object's action record
(store 0x83657A00). The prompt is shown as [hud.md](hud.md) describes.
`Pg.RemoveContextAction` (0x82338398, `ContextAction_Remove` 0x822072C8)
erases it.

**Taking a prompt** (`ContextAction_TakeScripted` 0x8222A5A8, each frame
from the game frame):

- It reads the queue of taken actions (0x832266D0).
- The taker must be `Upright`, or in the state hashed 0xC8886020, with
  column 0xB4DA003B (`Idle`).
- The record's text is hashed:
  - `[ContextAction.Subdue]` (0x56BE0C80), or 0x0C3AAD34 (Open: likely a
    variant of the same text), starts `Subdue_Start` 0x8225BE88. Then the
    prompt is removed.
  - `[ContextAction.Carry]` (0x0318D889), or 0xEE202FEC (Open), starts
    `Carry_Start` 0x8225C248. A taker in the 0xC8886020 state is first
    told to `Stand`.
- Any other text is left to the scripts.

**Subdue** (`Subdue_Start` 0x8225BE88):

- Only when the target is in `KnockedDown` `Idle` and has a character
  controller, and the taker holds no one.
- The taker turns to face the target (`HumanSM_FaceToward` 0x8225BD58).
- The target's controller is held. The two are attached
  (`HumanPair_Attach` 0x8225BCC8) and linked as holder and held
  (`HumanPair_Link` 0x8225B9A8).
- The taker is moved clear around the target, at 1 m
  (`HumanSM_PlaceClearAround` 0x8225C530).
- Both are sent the action `Subdue`. The state table plays the taker's
  side (`Upright` `SubdueAttacker`) and the target's side
  (`KnockedDown` `SubdueDefender`, then `Subdued` `Idle`).
- Both get flag 0x200 in their human record (store 0x83657304, +0x3C).

**The subdue ends** (`Subdue_Finish` 0x8225C070):

- This runs when the taker's `Upright` `SubdueAttacker` ends
  (`MeleeCombat_PairEvent` 0x8222A278).
- The pair is unlinked and detached. The target's controller stops being
  held.
- The taker's flag 0x200 is cleared. The target's flag 0x200 is cleared,
  and her flag 0x100 is set. Inferred: 0x100 means subdued.
- The target's chatter stops, and the chatter event 0x85648F87 is posted
  for her at priority 50. Inferred: her subdued line.

So the subdue lasts as long as the attacker's clip. No timer is involved.

**Carry** (`Carry_Start` 0x8225C248):

- Only when neither the taker nor the target has flag 8 and the taker
  holds no one.
- The target's controller is held and turned off.
- The two are attached with the attachment key 0xCBC1EB51 (Open: which
  bone or hard point) and linked.
- Both are sent the action `PickUp` (0xDCE70A72). Both get flag 8.

**The carry's own events** (`MeleeCombat_PairEvent` 0x8222A278):

- `Carrying` `PickUp` (0x4DC3936C) marks the carrier's flags
  (`Carry_PickedUp` 0x8225C458).
- `Carrying` `Drop` (0xB59DFC52) puts the prisoner down (`Carry_Drop`
  0x8225C890). The prisoner's controller is turned back on, the pair is
  unlinked and detached, and the prisoner's place is synced to the body.
- On an event in `Subdued`, the `[ContextAction.Carry]` prompt is taken
  away. If the target is not held by anyone, her 0x100 flag is cleared,
  and she goes to the death queue when the prompt was there. Inferred:
  this ends a prisoner who is no longer subdued.

**Lying still** (`KnockedDown_Step` 0x8225CAE0, per frame):

- A person in `KnockedDown` `Idle` gets up (`Stand`) once their time
  down (human record +0x38) has passed. A limp body (kind 0xC) must also
  have lain still over 0.5 s or been limp over 19 s.
- Getting up also takes away a `[ContextAction.Subdue]` prompt. So the
  player must subdue within the time down.
- The port already has this for the player and people
  (`combat.rs` `KnockedHer`, `npc.rs` `knock_down_for`).

**Loading the prisoner** (`Player_PickUseAction` 0x82432F68):

- The player's own prompt kind 18 (`StowHvt`, see `action_prompt.rs`) is
  offered when all of these hold:
  - she is in play;
  - her slot byte +0x44D is set;
  - her human record has flag 0x10 (carrying, which `Human.IsCarrying`
    0x82325068 reads);
  - the entrance picked for her (0x82299E48) has a free seat
    (`Entrance_FreeSeat` 0x822A6A90). That is a slotless seat flagged
    0x200000 on a vehicle that is not helicopter-only, or a slot whose
    seat no one holds.
- The on-foot handler (0x824333E0) checks the same seat when the button
  is pressed.
- Open: the exact seating call after it. A rider who carries another is
  kept linked in the seat (0x822A0C30 in [riders.md](riders.md)). The
  scripts' `ObjectInSeat` then sees the prisoner in the
  `ExtractionHelicopter`.

`Junk.Subdue` (0x82326C70) is a debug native: it adds a `Pickup` prompt,
clears the mind's +0x7CC byte, sends the action `Subdue`, and sets flag
0x100. The port's stub is right for shipped play.

## Port comparison

| What | 360 | Port today |
|---|---|---|
| Contract start, fee, bonuses, fail, retry | Scripts | Scripts run as they are |
| Kill vs capture pay | Kill half `nCash` (script halving) | From the scripts |
| Subdue | Prompt hash → `Subdue_Start`; paired `Subdue` action; ends with the attacker's clip | Matches: only from `KnockedDown` `Idle`, she faces them 1 m clear (`Player::start_subdue`), both clips play (`SubdueAttacker` 450c1354, 2.34 s; `SubdueDefender` 8a673369, 2.47 s), it ends with hers; `SUBDUE_SECONDS` only without the clip |
| Carry | `Carry_Start`; pair attached with key 0xCBC1EB51; `PickUp` on both | `n.carry(true)`; **invented** pose over the right shoulder |
| Load | `StowHvt` prompt (kind 18) at a free seat flagged 0x200000 | `StowHvt` at an entrance with a seat no one holds (`ride.rs` `stow_seat`); the press seats the prisoner, not her. The 0x200000 slotless-seat rule is not read |
| Getting up before the subdue | Time down; prompt taken away | Matches (`knock_down_for`) |
| Struggle minigame | None | None |

## Port checklist

1. Subdue and carry as the 360 does them (GAPS row 38):
   - the engine starts them from the prompt's text hash;
   - the subdue ends when the attacker's `SubdueAttacker` clip ends
     (drop `SUBDUE_SECONDS`);
   - set the subdued flag;
   - carry with the paired `PickUp` action and the attachment, not the
     invented shoulder pose.
2. Load the prisoner with the player's `StowHvt` prompt (kind 18) at an
   entrance with a free seat (`Entrance_FreeSeat`). Drop `LOAD_REACH`
   (GAPS row 39).
3. Pin the contract payouts with a scripted test: a capture pays
   `nCash`, a kill half, an override in full; and a fail with retry
   reloads "retry" (GAPS row 40).

## Open

- Which attachment point key 0xCBC1EB51 names: the carry pose comes from
  it and the `Carrying` clips.
- The second text hashes 0x0C3AAD34 and 0xEE202FEC.
- The seating call after the `StowHvt` press in 0x824333E0.
- What the slot byte +0x44D means.

## Function index

| Address | Name | Role |
|---|---|---|
| 0x823381E8 | `lua_Pg_AddContextAction` | Script prompt with a reach (2 m default) |
| 0x82338398 | `lua_Pg_RemoveContextAction` | Takes a script prompt away |
| 0x82207178 | `ContextAction_Add` | Stores the prompt record (store 0x83657A00) |
| 0x822072C8 | `ContextAction_Remove` | Erases it |
| 0x8222A5A8 | `ContextAction_TakeScripted` | Taken prompts: Subdue and Carry by text hash |
| 0x8222A278 | `MeleeCombat_PairEvent` | Subdue end, pick-up, drop, leaving `Subdued` |
| 0x8225BE88 | `Subdue_Start` | Face, attach, link, paired `Subdue` |
| 0x8225C070 | `Subdue_Finish` | Unlink; subdued flag; her line |
| 0x8225C248 | `Carry_Start` | Attach (key 0xCBC1EB51), link, paired `PickUp` |
| 0x8225C458 | `Carry_PickedUp` | Carrier's flags |
| 0x8225C890 | `Carry_Drop` | Detach and free the prisoner |
| 0x8225B9A8 | `HumanPair_Link` | Holder and held (+0x40, flags 0x60 and 0x40) |
| 0x8225BCC8 | `HumanPair_Attach` | Attachment table 0x83656008 |
| 0x8225BAD0 | `Human_SyncControllerToBody` | Controller to the object's place |
| 0x8225BD58 | `HumanSM_FaceToward` | Turn to face the other |
| 0x8225C530 | `HumanSM_PlaceClearAround` | 8 headings for a clear spot |
| 0x8225CAE0 | `KnockedDown_Step` | Get up after the time down; takes the Subdue prompt away |
| 0x82432F68 | `Player_PickUseAction` | Kind 18 `StowHvt` while carrying |
| 0x824333E0 | `Player_OnFootUse` | Press handler; re-checks the seat |
| 0x822A6A90 | `Entrance_FreeSeat` | Seat free for a prisoner |
| 0x82299E48 | `Player_PickEntrance` | The entrance nearest her of her list |
| 0x82325068 | `lua_Human_IsCarrying` | Flag 0x10 |
| 0x82326C70 | `lua_Junk_Subdue` | Debug subdue |
