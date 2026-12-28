# The UP HQ briefing camera looks into a wall

Functional bug · P2 · two faults corrected, the picture not yet shown right.
Refs #1735. Follows [U7](U7-hq-briefings.md); evidence levels are those of
[the fidelity README](../README.md). From the play log of 2026-12-24, OilCon002.

**Settled since (2026-12-27):** the camera looks against the bone's z axis, and
a briefing clip's root offset is kept, not pinned:
[hq-briefing-camera-axis-and-root.md](hq-briefing-camera-axis-and-root.md).
What is said below of +z and of the pin is as it was then.

1. **Original:**
   - The script attaches each actor to a hardpoint of the set
     (`hp_oc02_player`, `hp_oc02_starter`), gives them its transform and puts
     the camera's eye and look on the player's `Bone_Attach_Root` (read in the
     mission log). Recovered code: the cinematic camera is on that bone
     (0x824453C0) and follows it (0x824C75F0).
   - Recovered code: `Object.SetTransformToObject` (0x8232F510) calls
     `Hardpoint_Find` (0x8241E3D0), the world transform (0x823F8370) and the
     transform write (0x823F8178). Inferred from those calls and from the
     separate `SetPositionToObject` (0x8232F390): the actor is turned as the
     hardpoint is.
   - Unknown: which axis of the bone the camera looks down; what the script
     camera does with `CameraA`/`CameraB` events (`CameraMgr_Update`
     0x824BB8E8 passes them on); whether a raw clip's root offset is kept.
2. **Ours, before:**
   - An actor on a hardpoint got its place but the set's yaw. The log has yaw
     0.0 for both actors, who stand 1.05 m apart and talk to each other. Her
     whole pose, camera bone included, was turned wrong by the hardpoint's
     heading (`m2-game/src/api.rs`).
   - A clip was pinned so that the root's highest child on its first frame
     stood over her feet, that child taken for the pelvis
     (`m2-engine/src/anim.rs`, `BoundClip::measure`). A camera bone that is a
     child of the root and starts over the hips was pinned in their place.
3. **Difference:** a wall from very close, with the voices playing.
4. **Likely cause:** not proven. The first fault is certain in the code, but
   the hardpoints' headings are in the game's data, and it swings the camera
   round her with her pose: it spoils shots of the contact, while a shot of
   her would still hold her. So it may not be the whole cause. The second fits
   the log (the bone 2 to 4 cm from her origin across the floor, 1.05 m up,
   while the script's focus reaches 5.26 m), but a bone resting at the pelvis
   would log the same. Not the causes:
   - `Net.SendEvent_TeleportPlayerToHardPoint` (0x82329D20, a stub): the
     script's own move put her on the hardpoint, before and after it.
   - A stale pose: the logged node was sampled from the briefing's own clip.
5. **Evidence available:** play log and screenshot, the mapped 360 calls. No
   game files or 360 program were at hand for this work.
6. **Correction:** hardpoints carry their heading, and one put there takes it
   (`Hardpoints`, `set_hardpoint_yaw`); the pelvis is the skeleton's
   (`Skeleton::pelvis`). Left as they were: the z axis (inferred), the pin
   itself (invented), a pitched hardpoint (heading only), and hijacked
   vehicles' hardpoints, whose heading is not told (the vehicle's is used).
7. **Verification:** synthetic tests that fail without the correction:
   `one_put_on_a_hardpoint_faces_as_the_hardpoint_does`,
   `a_briefings_shot_frames_the_actors_on_a_sets_turned_hardpoints`,
   `a_camera_bone_over_the_hips_is_not_pinned_for_them`. Not fixed until a play
   test: take both UP HQ briefings and watch the picture. Then read:
   - `camera: on ...'s node ...`: now at each clip, each jump (`cut`) and every
     5 s, with the node's place and its three axes, where each person is by
     those axes, and what is solid along each, both ways. The camera is taken
     to look down +z. If over the shots the one speaking is near 1 or -1 on
     another axis, or near -1 on z, that is the one it looks down.
   - `raw-clip: ... it starts with the root at ...`: the camera bone's parent
     and place as the clip was made, which settles the second fault and what
     the pin takes out.
   - `raw-clip: ... camera events ...`: whether the jumps come at the cuts.
8. **Risk:** every actor and hero put on a prop's hardpoint now faces its way:
   all the HQ briefings, and arriving in an HQ or the PMC
   (`hp_playerA_enter`). Check she faces into the room there.
   The pelvis change reaches every clip bound to a skeleton, not only the
   briefings'. Where another child of the root starts over the pelvis (a
   lying or a death pose might), the clip's `pin`, `hips` and `turn` change:
   where the body stands over its place, and which clips count as standing
   when an idle or a gait is chosen. How many clips do is unknown without the
   game's data. Check people lying, dying and getting up, and idles.
