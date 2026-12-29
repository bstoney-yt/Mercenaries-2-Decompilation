# Player hijack and player melee

Round 83 (2026-12-03). This page answers two questions about the Xbox 360
program and its scripts:

- how the player's hijack plays: the button prompts and their timing, how
  it fails, and how tanks, helicopters and APCs differ;
- how the player's melee works: whether it has combos, what it deals and
  when it knocks down.

Addresses are in the Xbox 360 program (base 0x82000000). Script modules
are named by their module name, and the hijack scripts by the name the
vehicle's entrance gives (`hijack_m1a2`). Their listings stay local.
Everything is described in our own words; no decompiler output or script
bytecode is reproduced. Evidence labels are from [README.md](README.md).
Names in `code font` are the names in the project's Ghidra database.
The `Minigame` event's engine side is in
[script-event-kinds.md](script-event-kinds.md). The bash's boxes, push
and knockdown are in the port's `m2-engine` `melee.rs`.

## Summary

- **The hijack is a script.** The shared module `MrxActionHijack` and 26
  vehicle scripts that import it play every hijack. Each vehicle script
  lists its sections: animations, and between them a button test with
  its own button and time limit. The port runs these scripts as they are
  (`m2-game` `hijack.rs`). From samples.
- **Four rule sets.** Tank (0), helicopter (1), APC (2) and Solano (3).
  A helicopter hijack counts as a good start only while the helicopter
  flies. From samples.
- **Prompts are short.** A "press" test gives 0.5 to 1 s. A "tap" test
  (the tug of war on the hatch or door) runs up to 35 s against a
  simulated driver who taps every 1 s (tank) or 1.2 s (helicopter). From
  samples.
- **Any wrong button fails.** The engine fails a press, tap or alternate
  test on any other button. A timeout fails too. Traced. **Gap:** the port
  ignores wrong buttons in a tap.
- **Fast tapping matters.** In a tap test, each press is worth 1 minus
  the seconds since the last update. The engine passes that time. Traced
  (engine) and From samples (script). **Gap:** the port passes 0, so every
  press is worth a full point however slowly the player taps.
- **No melee combos.** Each new press of the bash button sends one bash.
  The bash is refused only while the attacker is already in a bash
  action. There is no other cooldown and no chain. Traced. Ported
  (`combat.rs` `takes_bash`; the invented 0.8 s `BASH_GAP` is gone).
- **Melee damage and knockdown** are as the port has them. The damage is
  the struck object's `MeleeBash` cell of the damage table. A person hit
  is shoved and knocked down for `BashKnockdownSeconds` (6 s) spread by
  ±20%, or 0.5 s for a player's character. Traced, already ported
  (`m2-engine` `melee.rs`).

## The hijack (`MrxActionHijack`)

From samples, unless marked.

**Sections.** A vehicle script gives a list of sections. Each section has
animation times (`nTime`) for the hijacker, the crewman and the vehicle,
and optionally a `miniGame`:

- `sAction` is the test: "press", "hold", "tap" or "alternate".
- `button` is the button to use.
- `nTimeOut` is the time limit, in seconds.
- A hold also has `nTime`, the seconds to hold.
- A tap also has `nDriverDifficulty`, the driver's seconds between
  presses (0.1 when not given), and `nSuccessThreshold`, the score to
  beat (3 when not given).
- `nHudButtonMotionSpeed` sets how the HUD button moves.

`OnMinigameStart` makes one `Event.Minigame` per test:
`{player, nTimeOut, sAction, button}`, or with the seconds added for a
hold.

**Results** (`OnMinigameStatus`):

- "success" plays the button sound and goes on to the next section.
- "failed" or "timeout" shows the fail on the HUD and plays the failure
  (`DoFailureAnimation`).
- "update" on a tap or alternate test goes to `HandleTapMinigame`.

**The tug of war** (`HandleTapMinigame`):

- Each player "update" adds 1 − v to the player's score, where v is the
  value the event passes.
- A timer presses for the driver every `nDriverDifficulty` seconds
  (`OnDriverSimulatedButtonPress`). Inferred: each driver press adds 1 to
  the driver's score.
- The first score over `nSuccessThreshold` wins the round, and both
  scores go back to 0.
- A round the player wins moves the hijacker one step on in the
  struggle's reactive loop (`nReactiveLoop` + 1) and plays it. Once that
  passes the number of hijacker animations, the hijack succeeds.
- A round the driver wins moves one step back. The pad rumbles for
  0.156 s.
- Below step 1, or on a timeout, the hijack fails.

**Failure.**

- `Vehicle.SetHijackSuccess(false)` is called, the HUD is hidden, and
  every event is deleted.
- The failure animations play, unless the vehicle script skips them.
- The hero is thrown into a ragdoll for `nKnockdown2` seconds (the
  vehicle script's value) before getting up (`OnRagdollMinigameDone`).
- The hijacker, the crewman and the vehicle are invincible for the
  hijack (reason "Hijack") until it ends.
- A tank's hijack motion is stopped (`Vehicle.StopTankHijackMotion`), and
  its main turret is turned back on.
- `Vehicle.HijackAbortDone` ends it. `tankhijack` never calls it:
  `Vehicle.HijackAbort` is what frees her
  ([gap note](gaps/hijack-hold-and-tank-steering.md)).

**Three vehicles' tests.** Each row is one test, in the order the script
plays them:

| Vehicle (script) | Rule set | Tests |
|---|---|---|
| M1A2 tank (`hijack_m1a2`) | Tank | press left stick left, 1 s; press Y, 0.75 s; tap B up to 35 s, driver every 1 s, beat 1; press A, 0.73 s |
| UH-1 (`hijack_huey`) | Helicopter | press left stick down, 1 s; tap Y up to 35 s, driver every 1.2 s, beat 1 |
| M2A3 APC (`hijack_m2a3`) | APC | press left stick up, 0.5 s; press X, 0.8 s |

The other 23 vehicle scripts follow the same pattern. Nine of the 26 use
the helicopter rule set. The port reads all of them from the install.

## The minigame event (engine)

Traced; see [script-event-kinds.md](script-event-kinds.md)
(`EvMinigame_Test` 0x82356730).

- The time left drops by the frame time. Below 0, the result is
  "timeout".
- A press test: the button is "success"; any other button (pad codes 1
  to 24) is "failed".
- A tap test: the button is "update", with the seconds since the last
  update as its value; any other button is "failed".
- An alternate test: the expected button, with the other one neither
  pressed nor held, is "update", and the expected button swaps. A button
  outside the pair is "failed".
- A hold test's seconds count from when it was made, not from the press.
  Down once they are up is "success", down before that "update" with the
  share of them gone by, and let go is "failed". No shipped hijack gets as
  far as one ([gap note](gaps/hijack-hold-and-tank-steering.md)).

With the value v = seconds since the last update, a tap 0.2 s after the
last is worth 0.8. A tap 1.5 s after the last is worth −0.5. To beat a
threshold of 1 the player must tap faster than the driver's pace.

## Player melee

Traced.

**The press** (`Player_OnFootUse` 0x824333E0):

- On a new press of the bash button (pad mask bit 0x100, newly set), the
  player's on-foot use posts message 0xBC11E4B7 {her, 0} on queue
  0x8323F3C8.
- There is no timer and no window: each new press posts one message.

**The bash** (`MeleeBash_Start` 0x8222A828, each frame from the game
frame):

- For each 0xBC11E4B7 message, an attacker whose current action is a
  bash (high 0x29EFE0B5 or low 0x47BC7419) is skipped. So presses during
  a bash are dropped, not queued.
- Otherwise:
  - it picks a target within 2 m (0x8222AE60);
  - it queries the two boxes ahead (0x8222AFE8);
  - it sends the high or low bash action;
  - it keeps the target at the human record's +0x44;
  - it snaps the attacker's facing to the target;
  - it sets a record in store 0x83658534 with 1.0 at +0x18 (Open: what
    that record is).
- What the blow does is in `m2-engine` `melee.rs` (0x8222B1A0,
  0x8222B2E8, 0x82423848): the damage table cell, the shove, and the
  knockdown time.

**Combos.** None. The only limit is the bash action itself: a new bash
can start as soon as the last one's action ends.

**Knockdown rules** (already ported):

- Every person a bash reaches is knocked down, whatever the damage.
- The time down is `BashKnockdownSeconds` (6 s registered) × (1 +
  0.4 (r − 0.5)), at least 1e-4. A player's character is down 0.5 s
  instead.
- A player who is hit takes only the damage and a 0.15 camera shake.
- Getting up waits for the time down and a still body
  (`KnockedDown_Step` 0x8225CAE0, see
  [contract-flow-and-hvt-capture.md](contract-flow-and-hvt-capture.md)).

## Port comparison

| What | 360 | Port today |
|---|---|---|
| Hijack sections, buttons, time limits | Vehicle scripts | Scripts run as they are |
| Tug of war | `HandleTapMinigame`: 1 − v per tap, driver every `nDriverDifficulty` s | Same script; v is the seconds since the last tap (`m2-game` `hijack.rs` `check_minigame`) — matches |
| Wrong button in a tap or alternate test | Fails | Fails (pad codes 1 to 24) — matches |
| Hold test | Running updates; fails on release | The same, at the scripts' ten checks a second ([gap note](gaps/hijack-hold-and-tank-steering.md)) |
| Tank steered while hijacked | -0.2, asked for by the `tankhijack` script alone | The same, not yet play-checked (same note) |
| Stick-turn test `r` | Present | Missing (no shipped hijack found using it) |
| Invincible while it lasts (hijacker, crewman, vehicle) | Until it ends, reason "Hijack" | Her and the vehicle, not yet play-checked ([gap note](gaps/hijack-invincibility-and-occupants.md)) |
| Passengers and gunners | Hostile ones get out by themselves (goal `exit`, 0x822D8F10) | Put out as it completes, not yet play-checked (same note) |
| Bash repeat | Refused only during a bash action | Same (`takes_bash`) |
| Bash damage, shove, knockdown | Damage table, `Bash` record, 0x82423848 | Ported (`melee.rs`) |

## Port checklist

1. Done: the `Minigame` event as the engine runs it (GAPS row 41), in
   `m2-game` `hijack.rs` `check_minigame`:
   - a tap's "update" passes the seconds since the last update;
   - a wrong button fails a press, tap or alternate test;
   - a hold sends running updates and fails on release.

   Check: tapping B every 0.5 s against the M1A2's driver wins its
   rounds, and tapping every 1.5 s loses them.
2. Bash repeat (GAPS row 42): drop `BASH_GAP`. Allow a bash whenever she
   is not in a bash action, and drop presses made during one.

## Moving during a bash (traced 2026-12-10)

- After each control message a person's wanted move is cleared unless
  the action's flag +0x21 is set (`HumanPhys_OnMessage` 0x82178630,
  [locomotion.md](locomotion.md)). From samples: `Upright` and
  `Crouched` `MeleeBash` set it (first word `TRUE`), `Upright`
  `MeleeBashLow` does not (`FALSE`). So she keeps moving through a high
  bash and stands for a low one. The port follows the table.
- The high bash's row lays it on `UpperBody` over `LowerBody`; no row
  does so for the low bash, which plays whole-body.
- Store 0x83658534, which a bash sets to 1.0 at +0x18, is read only by
  the AI's noise and interest code (`NoiseClass_Decay` 0x822F1968,
  `Interest_PickBest` 0x822F2910): a bash makes noise.
- Bash, fire and `GrabGrenade` also post facial expression 0xD3D137BC
  on queue 0x8320B490 (`Function_8241FE38`), not a movement change.

## Open

- The two actions 0x4BB71A5F and 0x5CBC3867 the on-foot use sends
  before the bash test (picked by a speed compare). These are not a
  melee combo: they come from another input.
- Whether any shipped hijack uses the stick-turn test.

## Function index

| Address | Name | Role |
|---|---|---|
| 0x824333E0 | `Player_OnFootUse` | Bash press posts 0xBC11E4B7 |
| 0x8222A828 | `MeleeBash_Start` | Skips an attacker in a bash; target, boxes, high or low |
| 0x8222AE60 | (see `melee.rs`) | Target within 2 m |
| 0x8222AFE8 | (see `melee.rs`) | Box query |
| 0x82356730 | `EvMinigame_Test` | The minigame's per-frame test |
| 0x8225CAE0 | `KnockedDown_Step` | Getting up |
