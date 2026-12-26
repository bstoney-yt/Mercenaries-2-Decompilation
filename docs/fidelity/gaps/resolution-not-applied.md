# A resolution chosen in the pause menu was kept but not drawn (issue 1750)

Functional bug · P2 · changed in code, needs a play check on Linux and Windows.
Seen in play on 2026-12-24: the native Linux build under XWayland, exclusive
fullscreen. The log kept the new choice and the picture stayed at 1920x1200.

1. **Original:** Unknown past the menu. No page here and no row of
   [coverage.md](../../coverage.md) maps the PC's video settings: the mapped
   program is the 360's, and the PC program that applied them is not read.
   Recovered data (`pause.rs`, `shell.rs`): the movies' video screens ask the
   library to step Resolution and Refresh Rate (`LTIVideoNextRes`...) and show
   the text they are handed.
2. **Ours, before:** the setting past those calls is the port's own
   (**invented**, `display.rs`), so there is no mapped behavior to differ from.
   What each mode did with a choice, read in the code:

   | Mode | Window | Surface | World |
   |---|---|---|---|
   | Windowed | asked for the size at once | follows the window | follows the window |
   | Borderless (the monitor's own size) | the monitor's | follows the window | follows the window |
   | Exclusive | the monitor asked for the mode at once; the window's size left to the window system | follows the window | follows the window |

   Nothing waited for the next start.
3. **Difference:** in exclusive, if the window keeps its size, nothing drawn
   changes, and neither the log nor the menu said so.
4. **Likely cause (inferred, not reproduced):** winit 0.30.13 on X11
   (`x11/window.rs` 771-807) sets the monitor's mode, moves the window and asks
   for fullscreen, but never asks for the mode's size. A window manager then
   resizes it. XWayland does not change the real mode, and the play log's
   window stayed at 1920x1200.
5. **Correction (invented):**
   - In exclusive, the world is drawn at the size of the mode taken, and the
     last pass stretches it over the window. This holds whatever the window
     system does, and again after a restart. A size the monitor does not list
     (a settings file from another one) or that does not fit the window whole
     is not drawn: the monitor's own, or the window's, is. The HUD and menus keep the window's size, so they stay sharp.
   - A second after a choice, the log says what was asked for and what the
     window, the surface and the world's images got.
   - If the window did not take the size, the open menu says so for 12 s: the
     world drawn at the size and stretched, or the size not to be had (one
     larger than the screen kept, or a window the system sizes itself).
   - The video screen shows the size drawn, not the window's, so keeping
     another setting does not undo the choice.
   - Vertical sync from the front end's video screen is applied at once. Only
     the pause menu's was (read in the code, not seen in play).
6. **Limits:** a chosen shape other than the window's (1024x768 on 16:10) is
   drawn with the window's proportions, with pixels that are not square: no
   black bars. In a window, the size the window system gives is what is drawn.
   At the start, winit's X11 gives a stand-in monitor with no modes where none
   is marked primary; the first real monitor is used then, so a kept mode is
   found (read in winit's code, not seen).
   Native Wayland was not looked at in play; winit ignores exclusive there.
7. **Verification:** tests without a window, game files or XWayland:
   `a_resolution_is_drawn_at_once_where_the_window_keeps_its_size` (with the
   restart), `a_resolution_the_window_takes_needs_no_note`,
   `a_size_that_cannot_be_had_is_said_plainly`,
   `a_kept_size_the_monitor_lacks_starts_at_its_own`,
   `the_video_screen_never_mixes_two_sizes`,
   `the_world_is_drawn_at_the_size_asked_for_up_to_the_windows`, and, on a GPU,
   `a_chosen_resolution_resizes_the_worlds_images`.
   **Play check**, on Linux (XWayland) and on Windows, in play:
   - Pause, Options, Video: with a rate chosen, pick 1280 x 720 and accept.
     The world should turn softer at once; on Windows the monitor should
     change mode. Then a size larger than the desktop, if one is listed, then
     `Windowed`, then the monitor's own size.
   - Turn VSync off and on, in the pause menu and in the front end.
   - Restart with 1280 x 720 kept: it should still hold.
   - Keep the lines with `video kept`, `display: resized`,
     `asked for ... got ...`, `display: start` and `vertical sync`.
8. **Risk:** where the mode is taken (expected on Windows), the window has the
   chosen size and nothing is stretched.
