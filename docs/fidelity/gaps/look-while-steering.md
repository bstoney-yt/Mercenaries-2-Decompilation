# Looking while steering: a tank's view locked, a helicopter did not turn

Functional bug · P1 · fixed in code, needs a play check. From the play test of
2026-12-24 (a Puma tank, a Kestrel helicopter; #1744).

The addresses below were traced in earlier rounds and are taken from the notes
named beside them. The 360 program was not at hand for this change, so nothing
was read in it again.

1. **Original** (recovered code, unless marked):
   - Tank: the camera lines up behind the hull on message 0x35924710
     (0x824C8AD0). `TankInputCtl_PostPadInput` 0x82430CD8 posts it with the
     A/X axis; the throttle is the larger of that axis and the left stick's
     along ([player-slot.md](../player-slot.md)). A look input over 0.1 (eased)
     ends the line-up (0x824C86E0).
   - Helicopter: the camera takes the right stick's up and down only
     (0x824C2480) and its yaw trails the heading by `YawLag` (0x824C1EB0). The
     pad handler 0x824307C0 turns the helicopter by the right stick's across
     (`crates/m2-alpha/src/pad.rs`, module notes).
2. **Ours, before:**
   - Tank: the camera was given the throttle, so the left stick counted as A.
     Each frame it dropped the eased look inputs. In the tests (a LAV III's
     inertia) a frame at 60 a second eases in 0.1 again, which only just
     ends the line-up: the view crawled at a tenth of its speed. Drawn
     faster, it stayed pulled to the hull.
   - Tank, by mouse: the pad handed the camera a resting stick even with no pad
     in use, so the rule that any mouse turn ends the line-up never ran.
   - Helicopter: since commit bca31c0d (2026-11-17), which rightly took the
     stick's across off the camera, it went nowhere, so the pad could not turn
     a helicopter. The mouse could.
3. **Difference:** the two reports. The notes and the port agreed on the
   camera's own rules; what fed them differed. One note was stale: `HeliLook`
   said the yaw lag was not ported, but `HeliFollow` has it since e5a8ed92.
4. **Cause:** those three (each shown by a test).
5. **Evidence available:** the notes above; no footage of either vehicle.
6. **Correction:** `crates/m2-alpha/src/drive_controls.rs` keeps the camera's
   drive axis (A less X) apart from the throttle, and turns a helicopter by the
   right stick's across.
   - **Invented:** W and S stand for the left stick, not A and X, as far as the
     camera goes. So the view stays where the mouse puts it; the camera reset
     still lines it up. The PC game's own rule is **Unknown**.
   - **Invented:** with the mouse, any turn ends the line-up and the pitch is
     held hard to its limits (`TankView::step`). The 360 has no mouse; the PC's
     rule is **Unknown**.
   - **Invented:** how far the right stick's across turns the helicopter: the
     camera's dead zone, then straight. That it is the right stick's across is
     recovered; what 0x824307C0 does to its value is **Unknown** (next point).
     The mouse's share is invented too: its turn this tick over the fastest turn.
   - **The stick-to-circle remap is not applied.**
     [animation-system.md](../animation-system.md) says 0x824307C0 "uses the
     same remap" (`Pad_StickToCircle` 0x8242DED8) as the car, without naming
     the stick. We take it to mean the left one (**inferred**): the sentence is
     about the car's left stick, the car's right stick is listed apart with no
     remap, and the remap works on a pair of axes, which the helicopter flies
     by on the left stick, while only one axis of the right one turns it. It
     matters: as described there, half a push straight to a side would come
     out at 0.96. If the code shows it on the right stick, put it in
     `drive_controls.rs`. On the left stick the port does not have it either,
     for a helicopter as for a tank (`tank_pad.rs`); that was so before.
   - **Inferred:** while A or X is held, a look eases in as one frame of the
     360's 30 a second would, at any frame rate: that the camera is updated
     once a frame at that rate. A LAV III's full stick then turns the view at
     about 0.57 rad/s, against 3 with the buttons let go.
7. **Verification:** in `drive_controls.rs`, through the pad's reading, the
   intent, the controls and the camera:
   `a_tank_driven_on_the_stick_looks_round_as_a_parked_one_does`,
   `a_tank_driven_on_a_looks_slowly_and_lines_up_when_the_look_is_let_go`,
   `a_tank_driven_on_the_keys_looks_where_the_mouse_puts_the_view`,
   `a_helicopter_turns_by_the_right_stick_with_its_view_trailing_it`,
   `a_helicopter_turns_by_the_mouse_the_way_the_stick_turns_it` (that one
   passed before too). `Game::step` needs a loaded world, so the tests do not
   go through it. They call what it and the window's pad reading call:
   `asked`, `ChaseDrive::of` and `Pad::drives_tank`. The camera's axis is a
   type of its own (`CameraDrive`), so handing it the throttle, the fault in
   the report, does not compile. They use made-up vehicles, not the Puma's or the
   Kestrel's records.
8. **Risk, and what is left:**
   - A helicopter has no look to the side of its own, as on the 360: the view
     swings only by turning it.
   - A tank driven on the keys no longer lines its view up by itself.
   - On the keys and mouse the pitch stops hard at the hull's limits every
     tick. Before, the resting stick eased it back. Over bumps a hull tipping
     past a limit may jerk the view, and leave it there.
   - A vehicle counts as a tank here when it is `tracked`. A wheeled one with a
     tank camera drives by the car's layout, as before (since #1550 it looks
     round by its seat's camera, [tank-camera-rig.md](tank-camera-rig.md)). That the Puma is
     tracked was not checked against the game's data.
   - Play check: in a Puma, hold the left stick ahead and to a side and look
     round with the right; then let the right go (the view stays). Hold A and
     let the right stick go: the view comes back behind the hull. On the keys,
     hold W and look with the mouse, also over bumps with the view at its
     highest and lowest. In a Kestrel, fly ahead on the left stick
     and turn with the right; it should turn that way, the view a little
     behind.
