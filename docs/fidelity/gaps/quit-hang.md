# U: The third Quit of one run never came back (reported 2026-12-24)

Functional bug, P2. **Open: narrowed down, cause not found, not fixed.**

1. **Original**: Quit leaves play through a game-flow state of its own,
   `Unloading` (0x7D0B162C: Enter 0x822101F8, Exit 0x822102A0, Update
   0x82210480), recovered code. Its Enter shows the loading movie and unloads
   (inferred, [game-flow.md](../game-flow.md)). What it does step by step,
   and any limit on its time: Unknown.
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
7. **Verification**: `unload.rs`'s tests (a stuck step is named, a quick one
   is not; the renderer, HUD renderer and sound made and let go five times in
   one process). They use no game files, window or island, and do not
   reproduce the hang. `--quit-check` now quits four times (it was two); it
   needs the game's files and was not run.
   **Play check**: start a game and quit to the menu four times in one run,
   at least once after an hour of play. If it hangs, keep the log's `unload:`
   lines.
8. **Risk**: the parts drop in the order they did before, except that the
   island goes just ahead of the rest of the game. A slow but healthy step
   over 10 s is reported as `STUCK?` too.
