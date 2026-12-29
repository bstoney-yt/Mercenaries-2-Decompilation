# Effects ran on after their object was removed

Visual discrepancy, P3. Follow-up of
[marker-smoke-colours.md](marker-smoke-colours.md). Read in the code of `main`
at e5ff5c25, and again at c02867c6: it did happen. **Corrected** for props. **Not yet seen in play,
and no picture or recording of the original was compared.**

## What the original does

| What | Evidence |
|---|---|
| An effect started on an object is an object of its own, linked to it (store 0x83656008) | Recovered code: `Effect_StartOnHardpoint` 0x8222FA68 |
| A script's `StartEmitter` (0x823341F0) and a model state's (verb 0x3347914F, 0x8222FA30) both start it there, so both are linked | Recovered code |
| `Object.Remove` queues the object, or takes it out at once when its second argument is true | Recovered code: 0x8232FCA8, 0x822567D0, 0x82256128, 0x82255FF0 |
| Taking it out first puts it to sleep with everything linked to it, then destroys it and what is linked | Recovered code: 0x82259B78, 0x82409E30 |
| Asleep, the effect loses its `RtVFX` record | Recovered code: 0x82404390 |
| Only an effect with a record is set to give off in a frame, so it gives off nothing more. Its run time and its emitters' rates make no difference: a burst is cut short too | Recovered code: 0x8240ADF8, 0x821DBE70 |
| The particles in the air lie in a buffer kept for each emitter, not each effect; neither the steps above nor the effect's release (0x821D8BF0) touches it | Recovered code: 0x821DABF0, 0x821DAE60 |
| Its sound is stopped as it goes to sleep | Recovered code: `SoundEffect_Deactivate` 0x82403918 ([audio.md](../audio.md)) |
| So the particles live out their lives | **Inferred** from the buffers' row; the step that ages them was not read for this |

**Effects meant to stay.** No exception for effects was found on this path.
The one there is concerns linked objects with an `EntranceParameters` record
(0x83653F54), which are unlinked and not destroyed; they are put to sleep all
the same. That no effect template has such a record was not checked. What stays
is what was never linked: an effect at a hit (`Effect_SpawnAtPointNormal`
0x821DD438) or a template spawned at a place, such as a refused call's smoke.

## The port

| | Before | Now |
|---|---|---|
| A script's effect on a removed prop | Ran to the end of its own time; only her marker's smoke and the fires were ended | Gives off no more from the next step; particles in the air run out |
| A model state's effect on a removed prop (a wreck's smoke) | Ran on, its fires too: it was tied to nothing | The same as a script's |
| Its looping sound | Ran on | Ends with the effect's object, as on `StopEmitter` |
| Asked for in the same step as the removal | Started after it, with nothing left to end it | Not started, nor is what a prop that caught alight was to show a step later. The original may show it for a frame |
| A burst (a rate keyed over time) that is stopped | Gave off to the end of its keys, on `StopEmitter` too | Stops at once |

`Command::Remove` in `mission.rs`, `Combat::object_gone`,
`Destruction::object_gone`, `ParticleDraw::object_gone`, `Particles::stop_owned`.

## Where the notes differ

- [particles.md](../particles.md) gave the rule for `StopEmitter` only; the
  port followed it for steady effects but not for bursts.
- [marker-smoke-colours.md](marker-smoke-colours.md) had the removal steps and
  named this gap for scripts' effects. A model state's have it as well.
- [coverage.md](../../coverage.md) lists the renderer's effects as ported and
  does not name this gap.

## Limits

- A model state's effect stays where it was started if its prop moves. The
  original's follows the prop. Unchanged.
- An effect of a part sent off as a body of its own is not tied to the object
  it left. Whether the original ends it with that is not read.
- The island's own explosives (`state_effects` in `game.rs`) and a layer's prop
  that blows up (`Destruction::set_off`) start effects tied to nothing.
  Unchanged.
- Lights an effect lit run to their own end. Unchanged.
- Props that go another way than `Object.Remove` are not covered: see the next
  section.
- A removed vehicle's exhaust, spray and wreck smoke stop when their source
  stops asking, up to 0.6 s later (`HOLD`, invented). Unchanged.

## The ways a prop goes, on main at c02867c6

Every place that takes a prop down (`Props::hide`) was looked up, at e5ff5c25
and at c02867c6. Main added none in between, and no new place that starts an
effect. The planes and bombs its air strikes take away are not props, and go as
they did before.

| Way | Its effects |
|---|---|
| `Object.Remove`, and all that goes through `remove_object` (`Command::Remove`) | End with it |
| Its layer is unloaded or swapped (`mission.rs`, `Command::Layer`) | Run on, as before |
| Its object is gone from the scripts' world with no `Command::Remove` (`break_props`) | Run on, as before |
| Deleted as it hibernates, fallen out of the world, or taken by the disposer (`props.rs`) | Run on, as before |
| Blows up (`destruct.rs`), is picked up (`placed.rs`), or is lifted by a magnet or carried in (`game.rs`, `mission.rs`) | Run on, as before |

All but the first were there before this change and are left as they were. In
the original, going to sleep alone ends the linked effects (0x82259B78), so
some of these are likely gaps too (inferred; which of its paths match ours was
not read).

## Verification

- `m2-alpha`: `a_removed_props_effects_end_with_it`,
  `a_prop_removed_as_it_catches_alight_shows_no_fire`.
- `m2-engine`: `a_burst_stopped_halfway_gives_off_no_more`.
- **Play check.** Call a supply drop with a smoke: about 10 s after the smoke
  starts, the grenade goes, the smoke is fed no more, and what is in the air
  drifts off. Then have a script remove a prop that smokes or burns: the same
  is seen there, its sound stops, and standing there no longer hurts. The log
  says `emitter: ... is taken away: N of its effects end`.
