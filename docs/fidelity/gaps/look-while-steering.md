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
   right stick's across. **Inferred:**
   - W and S stand for the left stick, not A and X, as far as the camera goes.
     So the view stays where the mouse puts it; the camera reset still lines it
     up. The PC game's own rule is **Unknown**.
   - While A or X is held, a look eases in as one frame of the 360's 30 a
     second would, at any frame rate. That the camera is updated once a frame
     at that rate is inferred. A LAV III's full stick then turns the view at
     about 0.57 rad/s, against 3 with the buttons let go.
   - The helicopter's turn is the right stick's across after its dead zone,
     straight. Whether 0x824307C0 bends it is **Unknown**.
7. **Verification:** in `drive_controls.rs`, through the pad's reading, the
   intent, the controls and the camera:
   `a_tank_driven_on_the_stick_looks_round_as_a_parked_one_does`,
   `a_tank_driven_on_a_looks_slowly_and_lines_up_when_the_look_is_let_go`,
   `a_tank_driven_on_the_keys_looks_where_the_mouse_puts_the_view`,
   `a_helicopter_turns_by_the_right_stick_with_its_view_trailing_it`,
   `a_helicopter_turns_by_the_mouse_the_way_the_stick_turns_it` (that one
   passed before too). They use made-up vehicles, not the Puma's or the
   Kestrel's records.
8. **Risk, and what is left:**
   - A helicopter has no look to the side of its own, as on the 360: the view
     swings only by turning it.
   - A tank driven on the keys no longer lines its view up by itself.
   - Play check: in a Puma, hold the left stick ahead and to a side and look
     round with the right; then let the right go (the view stays). Hold A and
     let the right stick go: the view comes back behind the hull. On the keys,
     hold W and look with the mouse. In a Kestrel, fly ahead on the left stick
     and turn with the right; it should turn that way, the view a little
     behind.
