# Low health: no red, and a heartbeat played as one sound

Changed 2026-12-30; not yet played.

Class: Known deviation. Mapped note it was compared with:
[death.md](../death.md) (survival mode).

As her health falls under 10, the hero's script starts survival mode: a red
layer over the screen and the cue `sfx_survival_lp`. The red was never
drawn, the cue's five tracks were mixed into one sound that looped whole,
and the pause menu did not silence it.

## 1. The red

- **Original**: a plain red image over the whole screen, 100 of 255, in over
  0.3 s, held until 3 s after her health fell, out over 3 s. Healing to 10
  starts the way out again, over 2 s. Her death ends it at once: the script's
  `OnDeath`, which the engine calls from its death handler (0x82289F40). A
  load's setup ends it over 0.1 s (`b4420059`). Source: the hero's script
  (`51728909`) and `MrxGui.FadeToColor` / `FadeFromColor`: Recovered data. No edge or
  blood texture was found. It is drawn over the widgets put up before it and
  under all Flash movies (0x82380E50, 0x82380868): Recovered code.
- **Ours, before**: the script ran and its widget faded, but in the
  mission's own Lua state, whose widgets nothing draws. The hero's `OnDeath`
  was called only when the alpha stood her up itself, after 30 s, and never
  when the scripts revived her.
- **Difference**: no red at all; drawn, it would have stayed up over her
  death, and the heartbeat with it.
- **Likely cause**: the HUD is drawn from a second Lua state, on its own
  thread. Only the Flash fade to black was carried over.
- **Evidence available**: the scripts, the 360 code above.
- **Correction**: `gui_runtime::player_cover` reads the fade a player owns
  from the mission's state; `GameHud::paint_covered` draws it over the HUD and under
  the first Flash movie. Times, colour and level stay the scripts'. The
  scripts' other fade, owned by no player (black, for movies and moves), is
  left as it was. The hero's `OnDeath` now runs as she dies, once
  (`Mission::object_hook`). It also has her survival system set up again as
  her health is next over 5, as the script says.
- **Verification**: tests in `gui_runtime.rs`, `mission.rs`, `gamehud.rs`
  and `ui.rs`, the death and the retry load with stand-in scripts;
  `--low-health-check` in the game, over the game's own HUD, with a death.
- **Risk**: another script that fades one player's screen would show now
  too, as it does in the original.

The port's own: the scripts run every 0.1 s, so the colour is drawn evenly
between their last two steps, 0.1 s late at most.

## 2. The heartbeat

- **Original**: five tracks, each a wave of its own (0x82844A20). Read from
  the 360's `vz.wad` (Recovered data):

  | Track | Starts | Plays |
  |---|---|---|
  | First beat | 0.024 s | once a pass; its track loops for ever, 0 to 0.801 s |
  | Second beat | 0.290 s | the same |
  | Loop | 0 s | its record repeats for ever |
  | Quiet loop (level 0.019) | 0 s | its record repeats for ever |
  | One-off (level 0.141) | 0 s | once, one of three variants at random |

  A track that loops starts its record again each pass (0x82842088,
  0x82841DA8, 0x82844BE8). Stopped, a wave goes out over its record's ramp
  (0x82844F30, 0x828378E8, 0x82838558). All Recovered code.
- **Ours, before**: the five mixed once and the mix looped.
- **Difference**: the one-off came again each round, the beats came only
  once a round, and the loops were cut to the mix's length.
- **Likely cause**: `play_flat_key` did not use a cue's tracks, as sounds on
  objects do.
- **Evidence available**: as above.
- **Correction**: a voice a track (`play_flat_tracks`), the beats by passes
  (`Layer::pass`), and out over the ramps when stopped. Any other endless
  mix the scripts start flat goes this way too.
- **Verification**: tests in `sound.rs` and `audio.rs`, on made-up sounds.
- **Risk**: a wrong read of the PC archive's track loops would play a beat
  once only; the log line `ui sound: sfx_survival_lp, by its tracks` says
  how each one plays.

Whether this is the rocket-like sound the playtest reports is not known.

## 3. The pause menu

- **Original**: it stops there with every other sound playing. Recovered
  code: the pause menu's enter (0x8220E0D0) sets the flag that stops the
  game's time (0x83133EEB, read by the frame clock 0x82258F98) and arms the
  sound system's pause (0x82C4CB0A).
  With no game time passing, the sound update (0x8235CD20) asks for the
  pause, and the frame's hand-off (0x8236BE50) pauses every cue playing on
  every emitter, whatever its category, and the music. That this cue is
  among them is Inferred: it follows from there being no exception in that
  loop, and was not seen in the running game. (PR 1933 had this whole point
  as Inferred, before the code was read.)
- One that is only started while the menu is up waits here too, for the cue
  may be read late: the port's own. The scripts do not run in the menu here,
  so none starts one there otherwise.
- **Ours, before**: the world, chatter, voice and music were held; this cue
  plays as an interface sound, which is not.
- **Correction**: cues played by their tracks carry a mark (`Play::waits`)
  that `Mixer::hold` honours. The menu's own sounds do not have it. The red
  stops where it is, since the scripts do not run there: Inferred.
- **Verification**: a test in `sound.rs`.
- **Risk**: a cue of the menu's own played by its tracks would wait too. None
  is known. Taking the mark off undoes it.

## Open

- An old save without the scripts' data is loaded into the running scripts
  (the port's own way). A red up then goes in the scripts' own time, 6 s at
  most.
- Two of the tracks have wobble events: the loop's pitch (period 3 s) and
  the quiet loop's level (period 5 s), 0x828444B0 and 0x82841308. Not done.
- A track with a count of passes, and track loops on objects and fires, are
  still played once.
- A beat longer than its pass would be cut at its end. These are not.
- The engine's own blur in survival mode ([death.md](../death.md)) was not
  looked at here.
