# HQ briefings: the camera looked backwards, and the clips' roots were pinned

Functional bug · P2 · two causes shown and corrected; not yet played.
Refs #1735. Follows [U7](U7-hq-briefings.md) and
[hq-briefing-camera-wall.md](hq-briefing-camera-wall.md), whose open questions
on the axis and the root this settles. Evidence levels are those of
[the fidelity README](../README.md).

1. **Original:**
   - **The way it looks (Recovered code).** The script camera's look
     (0x824C77E8), with "look along" on, takes the node `Hardpoint_Find`
     (0x8241E3D0) gives and looks along its third axis **negated**: -z. Only
     an object without that bone is looked along its own +z (0x82855FB8). The
     eye (0x824C7A28) is the node's place.
   - **What it is on (Recovered data, the HQ script).** In OilCon002 eye and
     look are the player's `Bone_Attach_Root`, "along" on, then the set's
     `hp_menu_camera` for the menu. In OilCon021 they are the intercom set's
     `hp_camera_a` and `hp_camera_b`.
   - **Where the actors are (Recovered data).** The script attaches each to a
     hardpoint of the set and gives them its transform. `hp_oc02_player` and
     `hp_oc02_starter` are 1.05 m apart and face each other.
   - **What the clip does to them (Recovered code).** The last flag that
     `Human.PlayRawAnimation` (0x82324C60, 0x82324990) reads goes into the
     animation's parameters (table 0x83656C20, +0x24). The driver takes it
     (0x82420A00) and answers "driven" (0x824216D8). For an attached actor
     0x824204B8 then writes the root's transform to the attachment's record
     (table 0x83656008): the clip's root moves the actor off the hardpoint.
     Of the scripts' calls only the briefings' frames have it on.
   - **Inferred:** that it is the root's whole transform, not the motion since
     the clip began. Some of 0x824204B8 is vector code the listing can't show.
     The data asks for it: the heroes' clips start with roots some 2 m apart,
     and only with the whole transform do Chris's and Mattias's open on the
     same place in the set.
2. **Ours, before:** the camera looked down +z (`camera_bone`,
   `m2-alpha/src/mission.rs`), and every scripted clip's root was pinned over
   the actor's place (`Rig::posed`, `m2-alpha/src/scene.rs`), her camera bone
   with it. The flag was not read (`m2-game/src/api.rs`).
3. **Difference:** the camera looked away from the two who talk, from a place
   up to 7 m from its own: a wall from very close, with the voices playing.
4. **Likely cause:** both, shown on the 360 disc's clips and set. Of 400
   moments of the briefing clip, how many have none, one or both of the two
   heads within about 32 degrees of the camera's axis:

   | Hero | As it was: +z, pinned | -z, pinned | **-z, driven (now)** |
   |---|---|---|---|
   | Chris | 399 / 1 / 0 | 239 / 83 / 78 | **1 / 285 / 114** |
   | Jennifer | 376 / 24 / 0 | 151 / 98 / 151 | **28 / 307 / 65** |
   | Mattias | 394 / 6 / 0 | 256 / 60 / 84 | **0 / 300 / 100** |

   (Chris with +z and driven: 399 / 1 / 0.) This counts heads near the axis,
   not what stands between. The starter was posed on the hero's skeleton. The
   intercom's two cameras also have the actors on -z (cosines -0.87 to -1.00
   on +z).

   Not a cause: `Net.SendEvent_TeleportPlayerToHardPoint` (0x82329D20, a
   stub). The script's own attach and transform calls place both actors.
5. **Evidence available:** the 360 code and scripts; the clips and sets of the
   360 disc, measured once outside the repository; the play log of 2026-12-24.
6. **Correction:** a camera on a bone or hardpoint looks against its z axis;
   the flag is read as 0x82324990 reads it (a nil is false, 0x82308230; each
   optional argument is taken only if it is of its type); a driven clip keeps its root. Still ours:
   - **Approximated:** the body is drawn where the clip has it, while her
     place in the game stays the hardpoint. After the scene she is there; where
     the original leaves her is not traced.
   - **Invented, unchanged:** clips played without the flag stay pinned.
   - **Unknown:** what the script camera does with `CameraA`/`CameraB` events.
     The bone's own jumps are cuts already.
7. **Verification:** tests that fail with the old behaviour put back:
   `a_camera_on_a_sets_hardpoint_stands_and_looks_as_it_does`,
   `a_camera_bone_at_floor_height_keeps_her_own_camera`,
   `a_briefings_shot_frames_the_actors_on_a_sets_turned_hardpoints`,
   `a_driven_clip_keeps_its_root_off_her_place`,
   `a_person_not_yet_drawn_says_their_lines_and_is_posed_when_drawn`,
   `only_a_briefings_frames_drive_their_actor_by_the_clips_root`,
   `the_wardrobe_dresses_her_and_briefing_clips_reach_the_game`.

   Play both UP HQ briefings. The cinematic should cut between shots of the
   hero, the contact or both at talking distance. Keep:
   - `camera: on ...'s node ...`: whoever a shot is of is near -1 on the third
     number, and `-z` of the solids is no wall in front of them;
   - `raw-clip: ... it starts with the root at ...`: ends in "it drives her";
   - `raw-clip: ... camera events ...`: whether the cuts come with them.
8. **Risk:**
   - **OilCon002's menu** may show no one. By the original's rule
     `hp_menu_camera` looks away from the contact's hardpoint, 0.6 m behind it.
     In the set's mesh the room is open 10.7 m that way. Whether the original
     shows this has not been seen: a picture of its menu would settle it.
   - Every script camera on a bone or hardpoint with "look along" turns round,
     in every HQ. The eight sets' menu cameras are mixed: some have the people
     on -z, others on +z.
   - A hero up to about 6 m off her place is drawn there, but her body in the
     world, and what goes by it, is not.
