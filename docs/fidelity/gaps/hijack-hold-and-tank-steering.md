# Hijack: the hold test, the steered tank and a failure never said to be done

Two things a hijack's script can ask for that the port did not do, and how she
gets the pad back when such a script fails. This takes over from draft pull
requests 1663 and 1863. Evidence levels are those of
[the fidelity README](../README.md).

## Who asks for them

- **Recovered data** (the 360's template database): 28 hijack scripts are
  named by a vehicle's entrance. 26 play through the shared `MrxActionHijack`;
  the F-35B's and `tankhijack` do not. `tankhijack` (entrance 0x80005FB0) is
  linked to one vehicle template alone, 0x8000638D, whose animation set is the
  M113's. The other M113s use `hijack_m113`. No layer in the 360 archive's
  blocks other than the terrain cells names 0x8000638D. Whether a terrain cell
  or a script brings one in is **Unknown**.
- From the scripts: `MrxActionHijack` can play a hold, but none of the scripts
  on it has one, nor has the F-35B's. `tankhijack` asks for a hold without its
  seconds, which the original refuses (below).
- From the script: `tankhijack` fails a player whatever she does. The
  refused hold is never answered, so its own limit (5 s in all) fails it. If
  her first action ends before that, the tug of war that follows fails it: its
  press test too is made without valid seconds and refused, so no press counts
  towards the 5 it wants. Worked out from the script, not seen played.
- From the scripts: only `tankhijack` starts the tank's steering.
  `MrxActionHijack` only stops it, after a tank's hijack.

So no shipped hijack shows the hold test, and one template can show the
steering.

## The hold test

`Event.Minigame` of type "hold". **Recovered code**: made by 0x823563F8,
tested each frame by 0x82356730, answered by 0x82356F40.

| | Original | Port before | Port now |
|---|---|---|---|
| Its seconds count from | when the test was made (+0x2C, not touched by a press) | the press | when it was made |
| Down, seconds not up | "update", with the share of them gone by | nothing | the same |
| Down, seconds up | "success" | "success" | the same |
| Let go since it was made | "failed" (the pad's released bit, 0x8220D4D8) | nothing | the same |
| Not pressed yet | nothing | nothing | the same |
| Time limit passed | "timeout", looked at before the button | "timeout", looked at after | the same, looked at first |
| Made without its seconds | refused | success as soon as it is down | never answered |

Two claims of draft 1663 do not hold against the code. It counted the seconds
from the press, and it let time held before the test count.

A button still down as a hijack ended stayed down for the next one, in both
places that play hijacks (`hijack.rs`, `ridehijack.rs`). `Mission::start_hijack`
now forgets it, and each tells what is down again. The original reads the pad
itself, so it has nothing to go stale.

**Still different:** the port's scripts run ten times a second, so "update"
comes ten times a second and not every frame. The port makes an event
without its seconds all the same, and drops it at its first check; what the
original's `Event.Create` hands back for a refused one was not followed.

## The steered tank

**Recovered code:** `Vehicle.StartTankHijackMotion` (0x82348020) posts the
steering input 0x3483DBF1 at -0.2 once, `StopTankHijackMotion` (0x823480B8)
posts 0. The tank's handler (0x82194298) keeps the last value. Left is
positive: the player's tank posts the stick's left less its right (0x82430CD8,
0x8242DED8). So the tank turns gently right, on the spot if it stands. When its
driver is taken out (0x822A2648) every input is cleared (0x8229EA68).

**Port before:** the command was queued and nobody read it.

**Port now:** the hijack keeps the value (`Game::hijack_steer`), and the
vehicle is driven with it each tick after the AI drivers, a pursuit's own
included (`hold_hijack_steer`). It ends with the script's stop, or as the hijack
completes, breaks off or is over.

**Inferred:**

- No other driver acts meanwhile, so the throttle is 0: the script turns the
  crewman's AI off just before. What the throttle was last left at is not
  followed.
- After `Vehicle.HijackAbort` the crewman drives again: the script turns his AI
  back on, and nothing in the original clears the steering there.

## A failed hijack that never says it is done

`tankhijack`, for a player, always fails. Its script (**from the scripts**) then
sets her `Upright` `MeleeKnockedDown`, calls `Vehicle.HijackAbort`, turns the
crewman's AI on and 2 s later sets her `Upright` `Idle`. It never calls
`Vehicle.HijackAbortDone`. The other script an entrance names that does not
play through `MrxActionHijack`, the F-35B's, ends the same way.

**Recovered code:** `Vehicle.HijackAbort` frees her by itself.

- It calls `Rider_AbortHijack` (0x822A3758): she is unlinked from the vehicle,
  put where she is at that moment, the byte that freezes her body (+0x224) is
  cleared, and rider event 1 is posted.
- A hijack puts a layer of its own on her pad (`PgPlayerModeMinigame`, vtable
  0x820D2F10, added at 0x822A3098). Its step (0x822A3C48) ends it on event 1.
- The layer she had while getting in (vtable 0x820ECC58) hands over to the
  on-foot layer (vtable 0x820ECC00) on the same event (0x82443DE0). Inferred:
  that layer is hers during a hijack too, as a hijack is an entering.
- `Vehicle.HijackAbortDone` (0x82347A18) only lets go of the record that
  `Vehicle.HijackStart` made (0x82348488). `tankhijack` makes none.

**Port before:** it gave her back only at `HijackAbortDone`, so she was stuck
until a save was loaded.

**Port now:** a hijack is over at `HijackAbortDone`, as before, or, after
`HijackAbort`, once the script has her `Upright` `Idle` again. From being
thrown off on she stays where she is and the vehicle no longer carries her.
Hijacks through `MrxActionHijack` end as they did: they call
`HijackAbortDone`, and the one path of theirs that sets her `Upright` `Idle`
(`ActionHijackCancel`) calls it in the same breath.

**Inferred:** the 2 s wait. In the original the pad is hers from `HijackAbort`
on, but the script has her knocked down until it sets her idle. That she can do
nothing with the pad while down was not traced. Nor was what switches her body
back on: `tankhijack` turns it off (`Object.DisablePhysics`) and never on.

**Invented:** as such a hijack ends, the port drops the events its script still
waits for, or they would break into the next hijack. In the original they run
on. `tankhijack` can leave one: its limit for the hold does not cancel its tug
of war, nor the other way round.

## Not ported

- The stick-turn test (type `r`). No hijack script uses it.
- The steering of a helicopter, a gunship's among them: the input is the
  tank's, and no helicopter's script starts it.
- The steering in PmcCon004's hijack (`ridehijack.rs`), a helicopter's, whose
  script never starts it.

## Tests

`hijack.rs` in `m2-game`:
`a_hold_tells_the_share_of_its_time_until_it_is_up`,
`a_hold_counts_from_when_it_was_asked_not_from_the_press`,
`a_hold_fails_once_let_go`, `a_hold_never_made_times_out`,
`a_hold_without_its_seconds_is_never_answered`,
`a_hold_event_lasts_until_let_go`,
`a_button_the_last_hijack_left_down_is_not_down_for_the_next` (`mission.rs`).
`m2-alpha`:
`the_scripts_steer_the_hijacked_vehicle_and_no_other` (`hijack.rs`),
`a_tank_its_hijack_steers_turns_right_until_told_to_stop`,
`a_pursuits_tank_its_hijack_steers_turns_right_too` (`game.rs`),
`a_failed_hijack_that_never_says_it_is_done_gives_her_back`,
`a_failed_hijack_that_says_it_is_done_waits_for_that`,
`thrown_off_the_vehicle_no_longer_carries_her` (`hijack.rs`). On
made-up data. Nothing here was laid beside a running original.

**Play check:** hijack a tank and an M113. Each should play as before: the
prompts, the tug of war, and at the end she drives off normally, with no turn
of its own left on. If the log says `hijack: the scripts steer the vehicle at
-0.2`, that one runs `tankhijack`, and goes differently: the vehicle should
turn slowly to the right until the hijack breaks off, which it always does.
About 2 s after she is thrown off she should be up, beside the vehicle and not
inside it, and walk, shoot and hijack again. Note which vehicle it was and
where.
