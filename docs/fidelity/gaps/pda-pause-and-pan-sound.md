# The PDA stops the game, and its map's pan sound stops with it

Added 2026-12-30 (#1640 and a playtest of 2026-12-29). Evidence levels are
those of [the fidelity README](../README.md). Addresses are the 360's.

**Two behavioral discrepancies, corrected in code, not yet played.** Play went
on under the open PDA. And the map's pan sound could play on after the PDA was
closed, until a later pan ended.

## The pause

| | Original | Level | Ours |
|---|---|---|---|
| What stops the time | `SetPlayerPDAWidget` (0x82321D40) asks for the state `PDA`, whose enter (0x82213070) sets 0x83133EEB and whose exit (0x822130A8) clears it. The frame clock (0x82217EB0, 0x82258F98) then gives the game no time; the real clock (0x82B7C730) runs | Recovered code | `Game::pda_pauses`, from the step after the one that opens it |
| When it is asked for | `MrxGuiPda`'s `Open` makes that call, and gives up before it while `MrxState` is locked, the PDA is suppressed, a system dialog box is up or something else holds the controls. `SetSuppressed`, which `MrxState` calls as it fades out and in, also closes an open PDA. With her place on the map given by the scripts (`SetFakePlayerLocation`, as `MrxHq` does inside) `Open` names no widget and then asks for the state `PDA` itself (`Sys.RequestGameState`), so the game stops there too. No widget alone asks for `InGame`, and only from the state `PDA`: that is how `Close` ends it, in an HQ as outside | Recovered data; what no widget does, recovered code (0x82321D40) | The key opens our PDA. The world stands once the HUD's own `MrxGuiPda` has asked for the state, either way (`Screen::pda_state`), and not while the mission's scripts lock (only until it is open) or suppress it (`pda_refused`) |
| A fanfare | `CommenceFanfare` suppresses the PDA, and `_DeleteFanfareWidget` ends that as the fanfare's widget is taken down (`MrxGuiHudMessage`). `Hud.Fanfare:Commence` only queues it: it starts at once when the queue is idle, else as the fanfare before it ends or as `MrxState`'s fade lets the queue go on (`MrxGuiInterface`) | Recovered data | The HUD's scripts do both to the HUD's PDA. The mission's scripts, in a Lua state of their own, run only the first, so there `Pda:SetSuppressed` does nothing when `MrxGuiHudMessage` calls it, whenever the fanfare starts. `MrxState`'s and `MrxBriefing`'s calls count |
| Online | The clock runs on under the PDA while 0x82DE698D is set. `Net.IsActive` (0x823283B8) answers with that flag | Recovered code. Who sets the flag was not found | A co-op session, hosted or joined, is not paused while it is on. A join that failed or whose host has gone, and a host that could not start, are over, and the PDA pauses again. That ours is such a session, also while a host waits alone, is **Inferred** |
| The scripts | `Event.TimerRelative` goes by the game's time unless asked for the real one; `GuiGameTimer` is given the game's time, `GuiUpdate` the real one ([script events](../script-events.md), [HUD](../hud.md)) | Recovered code | The same, in the contracts' scripts and in the HUD's. Posted events and the PDA's own screen run on |
| The sounds | The enter also arms the sound pause (0x82C4CB0A). With no game time passing, the sound update (0x8235CD20) pauses every sound playing and the music (0x8282E5E8), and until it runs again starts only the scripts' cues and voice lines (kinds 2, 4 and 5, 0x8235ED50) | Recovered code | World sounds, people's chatter, voice lines and music playing wait, new world sounds and chatter wait, and a line said in the PDA is heard |

Ours alone:

- **Approximated:** an interface sound already playing as the PDA opens plays
  on, where the 360 pauses it too. New world sounds wait and are heard after,
  where the 360 drops them.
- **Approximated:** the closing takes effect a step later than its key, and the
  scripts' clocks go in steps of 0.1 s, so up to that much more or less passes.
- **Inferred:** a line being said as the PDA opens takes that much longer until
  its callback. The 360 pauses its sound; when its callback comes was not read.
- **Inferred:** what is pressed in the PDA is lost as it closes, and what is
  still held then is hers at once: she walks, and an automatic gun fires. The
  360 keeps the pad's words whichever layer has the pad (0x8225D188) and starts
  a gun on the held trigger (0x824352F8, 0x824354D0); the PDA's closing itself
  was not traced. A trigger pulled in the PDA is no new pull for a gun that
  fires once a pull. The support menu alone wants a new press.
- **Approximated:** while the scripts refuse the PDA, ours is still up over the
  running game, where the 360 shows none, or shuts it. If they stop refusing
  with ours still up, the world stands then; the 360 needs the key again.
- **Approximated:** only the PDA's closing ends its state. The 360 has one
  state at a time, so another one asked for with the PDA up would end it. Ours
  has the pause menu over an open PDA, which asks for `ingame` as it shuts;
  the world then still stands for the PDA.
- **Approximated:** the HUD's PDA can open up to half a second after its key,
  and play runs on until it has.
- **Invented:** with no such HUD (the old one, or its scripts not running) the
  key alone stops the world.
- **Not changed:** the list of landing zones (a stand-in for the game's
  transit screen) does not pause. The 360's asks for the state `PDA` too.
- The screen's own fades (the scripts' black) run on in real time, as they did
  in the streaming wait. Which clock the 360 gives them was not read.

The saving notice counts down in `Game::step` before the pause is looked at, so
it runs on with the PDA open. Under the pause menu that step does not run, and
`waiting_tick` counts it, also with the menu over an open PDA
([the notice's own note](save-menu-notice-list-and-time.md)). The 360 runs its
save steps in the Pause state (0x8220E440 calls 0x8239D398), but the update of
the state `PDA` (0x822130D0) does not call them, and the five direct calls found
are all in other states' updates (**recovered code**). So there a notice up as
the PDA opens probably waits for it to close (**inferred**, not measured). Ours
ends on time in the PDA too, as it did before the PDA paused: **approximated**.

## The pan sound

The map's movie (read from the 360's archive) starts the loop
`ui_PDA_Map_Pan_lp` as a pan begins and stops it as the pan ends, by the stick
or by a move of the map to a place. It stops it, and both zoom loops, when it is
told `requestClose` (its `PDARequestClose`). **Recovered data.**

**The cause.** `MrxGuiPda` calls `requestClose` and deletes the movie's widget
in one go (its `Close`, recovered data). The 360 makes the call at once. Ours
kept the scripts' calls for the end of the frame, and threw them away with the
widget. A PDA closed during a pan therefore never said its stop. The next pan
took the loop over, and its end stopped it, which is the "until another left
click" of the report. The change of December 21 (#1724) handled a start and
a stop in one frame, which is another case.

Run in the port's own player, the 360's movie moved to a place in 0.2 to 1.2 s
with the sound on, stopped it at the end, and stopped it on `requestClose`.

Now the calls are kept and the movie hears them before it goes.

Ours alone, all **Invented**, as the PC movie's mouse code could not be read
here (the 360's movie has none):

- a movie's loops still on as it goes, or as it is started again, are stopped;
- the button counts as let go when the window loses the focus, and when the
  pause menu comes over the PDA;
- a movie hears the button let go only if it had the press. This goes for the
  pause menu as for the PDA: before, each heard every release. Without it the
  two lines above would tell a movie of releases it has no press for;
- a pan sound on for 0.25 s with nothing pushed and the map lying still is
  stopped, through the movie's own `soundPanStop`.

## Not compared, and still open

- **Not shown:** that the pan is heard only while the map moves, with the button
  held down and the mouse at rest. The 0.25 s watch waits for the button to be
  let go, so then the movie alone decides, and the PC's could not be read here.
- No recording or Xenia measurement of the PDA being opened was made or found.
- In play the loop was not caught in the act: the cause was found by reading
  and by the tests. The PC's movie may keep the sound on for a reason of its
  own; the 0.25 s watch is there for that.
- Whether the scripts' lock and suppression come and go in our play as on the
  360 was tried only with made-up scripts. The log says "PDA: the scripts would
  not have it open now" where they refuse.
- The fanfare hides the HUD (`MrxGuiManager.ToggleHud`) by the same two steps,
  and the mission's hide is still kept from the HUD only inside the call. Of a
  fanfare that waited in the queue it probably gets through and leaves the HUD
  asleep. That was so before this change, and was not seen in play or tested.
- The fanfare and the HQ were tried with made-up scripts too, which make the
  calls the original's make. The original's own scripts were read, not run.
- Play check: finish or start a contract, then open the PDA while being shot at.
  Open it in an HQ, and in a timed contract. Pan
  with the left button, let go inside and outside the window, change to another
  window with the button down, and close the PDA in the middle of a pan.
