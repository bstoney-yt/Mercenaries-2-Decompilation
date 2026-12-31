# A motorbike's handlebars look mirrored (animation discrepancy, P2)

Issue 1758, seen 2026-12-24 on OilCon021's Devastator (template
`Scooter_OC021`, model c25e48db): steering, the handlebars looked mirrored or
turned the wrong way. **What was seen is not established.** Her hands did
not go by the front wheel, which can look so and is corrected; the drawn fork
turns the right way in our code. A play check has to say.

**Since then** the bars were found to stay still on every motorbike, and which
node turns about which axis was read:
[torn-doors-broken-lamps-and-bars.md](torn-doors-broken-lamps-and-bars.md).

The addresses are from earlier rounds' notes. Neither the 360 program nor the
game's data was at hand, so nothing was read in them again.

1. **Original:**
   - **Hands** (recovered code, traced earlier: 0x8229BC50, 0x822A6538, in
     `crates/m2-alpha/src/hijack.rs`): a seat whose animation set is of class
     A14A4912 holds its `SteerSweep` clip at (angle + 45°) / 90°, the angle
     the car's steering wheel's (+0x84), held to 45° either way. Other seats
     take one of four banded clips (`SteerLeft45` and so on) by the steer.
   - **What sets that +0x84 angle:** the front wheel's step (0x821A0368),
     found since: [motorbike-hands-scale.md](motorbike-hands-scale.md).
   - **Which end of that clip is left: Unknown.** The notes disagree on the
     sign: the same function's bands have positive to the left; the bike's
     balance (0x8219D800) was read as positive to the right.
   - **Front wheel** (recovered code): each has an angle of its own
     (0x821A020C, [vehicle-physics.md](../vehicle-physics.md)).
   - **Fork and handlebars: Unknown.** The car's bone track
     (`CarPhysTrack_*`, vtable 0x820EB880,
     [animation-tables-and-bone-tracks.md](../animation-tables-and-bone-tracks.md))
     is named, but which bones it turns, and about which axis, is not written
     down. Nor is what reads `SteerMaxVisualAngle` (+0x008 of
     `_CarPhysicsV2`), which may set how far the drawn wheel turns.
2. **Ours, before:**
   - Hands: the clip was held by the stick, at once and to its end at full
     stick, where the wheel swings at the record's speed to the record's lock.
   - Its end was taken as a left turn.
   - Fork: every node under the front wheel's turns with it, about the
     vertical through the axle (`VehicleSpec::posed_nodes`).
3. **Difference:** with the stick thrown over, her hands were at the other
   end while the wheel, fork and bars were still turned the first way. If a
   clip runs from left to right, they were mirrored all the time.
4. **Not the cause:**
   - **A missing steering clip.** The log of that session has the Devastator's
     `SteerSweep` clip (faa7ad70). Its line `steering clips [None, ..]` is of
     the banded clips, which no bike in that log has.
   - **The sign of the fork's turn.** A positive angle is a left turn for the
     physics and for the drawn nodes alike; a test now holds them together.
5. **Evidence available:** that log (sessions' lines only, not in the
   repository), the notes above. No footage or recording of a bike steering.
6. **Correction**, drawn only:
   - Hands are held by the 360's formula, with our front wheel's angle for
     its +0x84 one (`hands_at`, `crates/m2-alpha/src/bars.rs`). Since then
     hands and bars go by that one itself:
     [motorbike-hands-scale.md](motorbike-hands-scale.md).
   - Which end is left is measured from the clip: the end at which the line
     through her hands is turned left. **Inferred**: that the original's
     hands go with its handlebars. **Invented**: a clip turning them less than
     5° is taken as before.
   - A bike whose `_CarWheel` nodes are not at its drawn wheels has its springs
     in the records' order. Its front wheel and fork could so be drawn with
     the back wheel's angle, 0. Each now takes its own axle's
     (in `VehicleSpec::posed_nodes`). Whether any bike is so is not known; the
     log line says.
7. **Other vehicles:**
   - **Every bike of that class changes as the Devastator does** (in that log
     also the Chopper and the Sportbikes): the hands lag with the wheel, and
     at full stick stop at the wheel's angle, short of the clip's end where
     that is under 45°.
   - Any other vehicle of the class that is not a boat goes the same way.
   - Forks and bars are drawn as before, but for the springs' case above.
   - Boats, and cars with banded clips, are unchanged. People riding bikes in
     traffic still sit in their `Idle` clip.
8. **Verification:** `the_bars_and_her_hands_turn_with_the_front_wheel`,
   `her_hands_wait_for_the_wheel_when_the_stick_is_thrown_over`,
   `a_bikes_front_wheel_is_drawn_with_the_front_springs_steering`,
   `one_line_names_a_bikes_steering_nodes_and_clip`. All on made-up bikes and
   clips.
9. **Open, and the play check:** sit on the Devastator, steer left and right,
   and watch the bars, the front wheel and her hands together. Keep the line
   starting `bike steering parts:`. It names the nodes that turn with the
   front wheel, those above it that stay still, the springs' places, and the
   clip with the way its hands turn (or the banded clips).
   - If the bars stay still while the wheel turns, a node in the `still
     above it` list may be the fork.
   - If they turn but slide sideways off the steering column, the axis is
     wrong: turned about the vertical, bars set back from the axle swing out
     to the other side. The nodes' lean in the line shows whether the model
     gives a raked axis. To settle it, read `CarPhysTrack_*` in the 360
     program.
   - The Sidecar Motorcycle (four drawn wheels, three springs) is not
     covered by the springs' correction.
