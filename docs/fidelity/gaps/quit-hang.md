# U: The third Quit of one run never came back (reported 2026-12-24)

Functional bug, P2 (issue 1730). **Open: not reproduced, cause not found. A
stuck quit now ends the program instead of standing for ever.**

1. **Original**: Quit leaves play through a game-flow state of its own,
   `Unloading` (0x7D0B162C: Enter 0x822101F8, Exit 0x822102A0, Update
   0x82210480), recovered code. Its Enter shows the loading movie and unloads
   (inferred, [game-flow.md](../game-flow.md)). One of its waits has a limit
   (traced): its third step goes on without the loading movie after 2.0 s
   (0x820C77A4) on the state's clock. Its second, fourth and fifth steps
   wait too, the fifth for the resource manager's counts to reach zero, with
   no time limit in that function (recovered code). The later steps' waits
   were not traced. Whether it ever ends the program instead: Unknown.
2. **Ours**: no such state. `App::start_again` (`main.rs`) drops all of play
   on the main thread in one go, then builds it again in the same window.
   Nothing is drawn meanwhile, so the last frame (the pause menu) stays up
   and the window answers nothing.
3. **Difference**: the third Quit of a run stayed on the pause menu for at
   least 92 s and had to be ended from outside.
4. **Likely cause**: Unknown. Where it stuck is narrowed below.
5. **Evidence available**: that session's logs and thread list (not in the
   repository). Linux, NVIDIA, Vulkan.
   - The old world went in 0.3 s at the first Quit (under 30 s of HUD time)
     and 7.4 s at the second (about 450 s). The third came after about
     4,680 s and had not ended when last looked at. Three points: longer
     play may make it slower, so a very slow unloading is as open as an
     endless one.
   - The main thread was running (77% of a core averaged over the whole
     run). The other threads were the pad's two, the HUD's (waiting) and one
     unnamed, waiting in a poll.
   - Gone: the `asset loader`, `texture levels` and `sound` threads. The
     fields drop in order, so (inferred) the renderer, the game and the
     sound's output had gone.
   - Still there: the HUD's thread, whose last words (`hud events at end`)
     never came. It ends when `Hud::game` drops, so (inferred) that had not
     been reached.
   - Between the two are the rest of `GameAudio`, co-op, the pad and the
     HUD's `egui_wgpu` renderer. The renderer is the first suspect
     (inferred): its textures should be the last hold on the graphics device,
     so the driver's own teardown would run there.
   - Not the PDA state left by the ride home: the scripts asked for
     `unloading`, and nothing in the unloading waits on a script state.
   - `multiply.rs`'s buffers, held by that renderer, do not grow with play:
     at most 4,096 are kept.
6. **Done so far** (**invented**, `unload.rs`): every step of the unloading
   is said in the log as it begins, with what the last one took. A watchdog
   names a step still going after 10 s, then every 30 s, and on Linux lists
   the threads with their processor time. It does not end the hang.
   **Next**: from a log that shows the step, or a stack trace taken while it
   is stuck, fix that step.

   **Waits without end on the quit path** (read in the code, 2026-12-27;
   none is shown to be the reported one):

   | Step in the log | Where it waits | Limit of its own |
   |---|---|---|
   | the last frame, the renderer | `Submitter` joins the thread that submits and presents (`submit.rs`) | none |
   | the renderer, the HUD's renderer and the graphics device | wgpu 30 waits for the device to be idle as the swap chain and the queue go: Vulkan's `vkDeviceWaitIdle` and `vkQueueWaitIdle`; on DX12 the queue's wait is `INFINITE` | none |
   | the streamed island and its loader | `Loader` joins its thread, which first works off what was asked of it (`stream.rs`) | none |
   | the sound's output | Windows: cpal joins the device's thread. Linux: the player is killed and waited for, its thread left after 0.5 s (`pipe.rs`) | Linux's thread only |
   | the front end and movies | the killed `ffmpeg`s are waited for (`movie.rs`) | none |
   | the new world starting (after a Quit to the front end) | the renderer, the scene and the front end are made anew on the main thread (`App::start`); its waits were not gone through | none |
   | the log and the process's end | Windows: `errlog::finish` waited for the log's writer. **Shown to block**, below | 5 s now |
   | after `main` returns | the C library's exit handlers and the libraries' own clean-up; Windows ends all other threads, the limit's too, before the latter (Microsoft's `ExitProcess` page) | not run now |

   Not waited for: the scripts', HUD's, co-op's, pad's, texture and other
   loading threads; they end by themselves or with the process.

   **Changed 2026-12-27** (all **invented**):
   - `errlog::finish` leaves the rest of the log unwritten once the log has
     taken nothing for 5 s. Before, a standard error nobody reads kept the
     process for good. Only Windows has that writer, and the report is from
     Linux: it is a fault of its own.
   - Closing the program (the front end's Exit, the window's close button,
     Quit without a front end) is said step by step too; it was not logged
     at all. Once one step has taken 180 s the process is ended from another
     thread, the log naming the step (`GIVEN UP at`), with exit code 0.
   - Closed in time, the process ends itself once the log is out
     (`unload::end_if_closed`) and no longer returns from `main`: no exit
     handler or library clean-up can hold it.
   - Quit to the front end: once one step of the unloading, or of starting
     again after it (four steps), has taken 180 s, the program ends the same
     way with exit code 1, so the launcher says it stopped. The 180 s are not
     evidence that a longer one never ends.
   - The limits are a step's, not the whole quit's, so that a slow machine is
     not closed while its quit goes on step by step. At first they were 15 s
     for all of closing and 180 s each for all of unloading and all of
     starting again. Drawing in software (Microsoft Basic Render Driver,
     DX12, debug build, no game files) the renderer's step alone took 22.2 s
     on the development PC, then ended by itself: 15 s would have cut it off.
     On GitHub's machine it passed the 5 s the test had set.
   - Each limit is set before the quit's own line goes to the log.

   **Still without a limit**: the front end's first frames after a Quit (a
   window that is not shown may get none, which is no hang); loading a save
   in play (logged only); and a log that takes nothing before the quit is
   taken up, which stops the game at its next line anyway.
7. **Verification** (Windows): `tests/quit_ends.rs` runs the program
   (`--quit-limit-check`). Without game files it opens the game's own window,
   quits by the same code as the menus, and gets stuck where told: as the
   renderer goes (closing, and to the front end), as the game starts again
   (also after a renderer slower than the limit of the stuck step), with a
   log that takes nothing (both ways), and in an exit handler. The check's
   limit is short only where it can get stuck, so the machine's speed does
   not matter; it is the check's own, so that a limit in play is a step's is
   tested in `unload.rs`, not here. With the matching piece of the first
   change taken out, the process never ended in each. The menus' own buttons were not pressed.
   `unload.rs`'s tests: a stuck step is named, a quick one is not; a quit
   whose steps each end in time is not ended, however long it is in all; the
   renderer, HUD renderer and sound are made and let go five times in one
   process. They use no game files, window or island, and do not reproduce
   the hang. `--quit-check` now quits four times (it was two); it
   needs the game's files and was not run.
   **Play check**: start a game and quit to the menu four times in one run,
   at least once after an hour of play, then Exit from the front end. If a
   Quit stands still, wait up to 6 minutes: the program must end by itself.
   Keep the log's `unload:` lines, above all `STUCK?` and `GIVEN UP`.
8. **Risk**: the parts drop in the order they did before, except that the
   island goes just ahead of the rest of the game. A slow but healthy step
   over 10 s is reported as `STUCK?` too.
   Drivers and libraries no longer get their clean-up at the process's end
   (all graphics and sound are let go before it). A step that would have
   ended after its limit is still cut short, on a machine slow enough: nothing
   tells it from one that never ends. When closing,
   only the clean-up is lost (saves and settings are written as they are
   made); on the way to the front end, the program closes instead of
   showing it. Linux was not built or run.
