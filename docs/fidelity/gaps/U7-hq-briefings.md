# U7: Faction HQ briefings show floor level with nobody, and the contact is silent

Functional bug · P2 · still needs a play check and the game's data. The
fields and evidence levels are those of [the fidelity README](../README.md).
From the play report of 2026-12-24, both Universal Petroleum HQ briefings.
The camera's axis, inferred below as +z, is -z in the 360 code:
[hq-briefing-camera-axis-and-root.md](hq-briefing-camera-axis-and-root.md).

1. **Original:** the script puts the camera's eye and look on one node (read in a mission log): OilCon021's intercom scene on the set prop's `hp_camera_a` and `hp_camera_b` in turn (`0x4000024c`, `_ocoutpost_exterior_job`); OilCon002's cinematic on the player's `Bone_Attach_Root`, and its menu after it on the set's `hp_menu_camera` (`0x40000272`). Recovered: `name_hash("Bone_Attach_Root")` is 0x31DB4F50, the bone the cinematic state's camera is made on (0x824453c0), and the script camera follows an object and its bone (0x824c73b8, 0x824c75f0). Inferred: the clip held on her moves that bone to frame the shot. Unknown: which axis of a node the camera looks down, and what `CameraA`/`CameraB` events do.
2. **Ours:** the camera stands on the set's hardpoint or the posed bone and looks down its z axis (inferred axis; `m2-game/src/script_camera.rs`, `place_camera_bones` and `camera_bone` in `m2-alpha/src/mission.rs`). Where eye and look are one node that the model lacks (or `Bone_Attach_Root` is within 0.5 m of floor height), her own camera is kept (invented). A person the scripts make keeps the move and turn they are given before they are drawn (`People::move_scripted`); one already in play is moved and goes on with what they were doing (following her, a route), and a many-worded template name no longer leaves them out. One not drawn yet still runs their clip's events (`m2-alpha/src/raw.rs`; invented).
3. **Difference:** was a level view at floor height (bones and hardpoints stood at their object's place: her feet, or the set's origin), no contact and no lines of theirs.
4. **Likely cause:** as above. The hero did reach the hard point (the log puts her at the set's `hp_oc02_player`), so the stubbed `Net.SendEvent_TeleportPlayerToHardPoint` is not the cause.
5. **Evidence available:** play log, script camera's 360 code.
6. **Correction:** done; see Ours.
7. **Verification:** synthetic tests only (`a_camera_on_a_sets_hardpoint_stands_and_looks_as_it_does`, `a_briefings_camera_stands_where_the_game_says_her_bone_is`, `a_person_the_scripts_make_and_move_stands_where_they_put_them`, `a_follower_the_scripts_move_still_follows`, `a_person_not_yet_drawn_says_their_lines_and_is_posed_when_drawn`). Not fixed until a play test: take both UP HQ briefings and read the `camera: on ...'s node` or `camera: ...'s node ...` lines (each scene and the menu), `raw-clip: ... Bone_Attach_Root` and `people: the scripts' ...`.
8. **Risk:** any script camera on a bone or hardpoint of a person or prop now follows it, not the object's place (hijacks among them). A hardpoint whose z axis isn't the way it looks would face the wrong way.
