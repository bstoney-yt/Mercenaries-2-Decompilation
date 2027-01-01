# A turning vehicle jitters and smears (visual discrepancy, P1)

Reported 2026-12-24, and earlier: turning in any vehicle, its model seemed
to jitter, with artifacts on the screen almost like motion blur.
PR 1593 (commit 28c08ae2) did not end it. Two causes were found in our code and changed. Whether they
are all of what was seen is **not established**: a play test has to say.

1. **Original**: the car and boat camera's follow heading is pulled by a
   spring once an update (0x824C07F8, recovered code), and the motion blur
   moves each pixel by the camera's move since the last frame (0x821BA898,
   recovered code). The 360 draws one picture for each update (inferred
   from its 30 fps frame), so neither has anything between updates.
2. **Ours, before**:
   - `CarFollow::step` (`crates/m2-engine/src/pad_camera.rs`) stepped the
     spring 30 times a second while the car turns 60 times a second.
   - The window draws as often as the display asks
     (`State::frame`, `crates/m2-alpha/src/main.rs`) and steps at 60 Hz. A
     frame with no step compared the camera with itself: no blur.
3. **Difference**, measured on made-up data:
   - At 1 rad/s the view turned every other step, so the car's nose moved
     4.4 px to and fro 30 times a second (1920 wide, camera 8 m back), and
     the world turned about 37 px every other step instead of 19 px every
     step, the blur's length with it. Cars and boats.
   - Drawn more often than 60 a second (or when a 60 Hz display's timing
     skips a step), the blur came and went: a quad's edge 41 px soft on the
     stepped frame, 0 px on the repeat. Every vehicle, and on foot.
4. **Likely cause**: those two (the second inferred to be seen as jitter;
   nobody has watched it with and without).
5. **Evidence available**: the 360 program; the port's code. No footage of
   the fault, and the refresh rate of the player's display is not known.
6. **Correction** (both **ours**, nothing of the 360's):
   - Between the spring's steps the view turns on towards where the next
     step will take it (its velocity after that step's pull). The spring is
     unchanged: it, its target and the look's fade are given the view
     without what was added. While the stick is held the view goes on from
     what is on screen.
   - A frame with no step keeps the last one's blur constants and which
     things had moved (`set_repeated_frame`, `Places`). The blur's length
     and where it runs are unchanged.
7. **Verification**:
   - `a_turning_car_stays_put_against_its_chase_camera`: a settled turn
     drawn at 144 Hz; before 4.4 px between frames, after under 0.5 px.
   - `a_car_turning_in_does_not_shake_against_its_camera`: the turn's
     start; the nose's pace changed by up to 0.81 px a step with the view
     turned on at the last velocity, 0.22 px now.
   - `the_car_cameras_spring_does_not_pull_from_the_view_between_its_steps`:
     creeping, the spring goes as it does stepped 30 times a second.
   - `a_repeated_frame_keeps_the_blur` (GPU: before 41 px then 0 px, after
     41 px and 41 px; and the switch below turns the blur off) and
     `a_repeated_frame_keeps_what_had_moved`.
8. **Risk, and what is left**:
   - **Tanks and helicopters**: their cameras have no such spring, and a
     60 Hz display that keeps time draws no repeated frame. There neither
     change alters anything, so if they jittered on such a display the
     cause is still to be found.
   - Not changed: we draw the last step as it is, with no blending between
     steps, so at a display rate that 60 does not divide into, the whole
     picture advances unevenly. The car and its camera come from the same
     step, so this does not shake one against the other.
   - Not changed: a trail round the vehicle. The blur's four taps for a
     pixel reach half its movement either way (`motion_blurred`,
     `crates/m2-render/src/gpu/post.rs`), so beside the vehicle they read
     its colour. Worked out from the shader, not measured in the game: at
     a velocity scale of 0.25, a view turning 1 rad/s, 1920 wide at 16:9,
     the middle of the screen moves 21 px a step, so the reach is about
     2.7 px (5.4 px when two steps fall in one frame); the car's own travel
     adds to it towards the edges. The 360's stencil test is on the pixel
     being blurred (0x821C4498), and its taps are not tested where they
     land, so it has the trail too (recovered data; see
     [finishing-pass-depth.md](finishing-pass-depth.md)).
   - Not changed: glass and other see-through parts take the blur of what is
     behind them.
   - Play test: drive a jeep, a tank, and a boat or helicopter through tight
     turns. If something is still wrong, set `motion_blur = false` under
     `[window]` in the settings (ours, for this) and drive again. What is
     gone then is the blur's doing (the trail, or its coming and going);
     what stays is the model or the camera moving. Then, with the blur back
     on, try `max_fps = 60` and then `vsync = false`. Say which differ, and
     the display's refresh rate.
