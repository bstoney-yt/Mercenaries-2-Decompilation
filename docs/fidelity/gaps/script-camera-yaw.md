# The scripts' camera yaw, and the turret camera's aim assist

Behavioral discrepancy · P3 · `Camera.SetYaw` fixed in code, needs a play
check; the turret camera's aim assist is not ported. The audit of 2026-12-27
([mapped-vs-playable.md](../../mapped-vs-playable.md), system 8) named four
camera parts as missing. Checked on main (c02867c6):

| Part | On main | Where |
|---|---|---|
| Car camera's drift back | Already there | `CarFollow` (0x824C0AA0, 0x824C02A8, 0x824C0040), run by `Player::chase` |
| Helicopter camera's yaw lag | Already there, since e5a8ed92 | `HeliFollow` (0x824C1EB0), run by `Player::chase` |
| `Camera.SetYaw` | Queued, never read | Ported here |
| Turret camera's aim assist | Missing | Not ported, below |

That page is not edited here, so two of its rows are out of date and this
note stands in for them:

- 4a, row 8 (Camera): only the turret camera's aim assist is still not ported.
  The car camera's drift back and the helicopter camera's yaw lag are in the
  code. `Camera.SetYaw` had no effect and is ported since, not yet played.
- The table of natives that do nothing the player can see: `Camera.SetYaw`
  is no longer "queued, never read".

## `Camera.SetYaw`

1. **Original** (recovered code): `Camera.SetYaw(camera, degrees)`
   (0x82316BA8) makes the angle radians and hands message 0xC5F069BC to the
   camera the player's view has now (0x82316A00). It answers true, false when
   there is no such camera, and nil for a missing argument. Each camera class
   has a message handler (its table's +0x18). Two of them read this message:
   - **On foot** (0x824C5E18): the yaw becomes the way she faces plus the
     angle, and then the angle is added once more (0x824C5F5C to 0x824C5F9C).
     So 0 puts the view straight behind her, and any other angle counts
     twice. The pitch stays. If her place is not found, only the second
     step runs.
   - **The scripts' camera of a scene** (0x824C73B8): its view is turned level
     to that yaw about the world's up. Its place stays. The next rebuild
     (0x824C75F0) replaces it.
   - The car's (0x824C0DF0), helicopter's (0x824C2480), tank's (0x824C8AD0),
     turret's (0x824C94F8), binoculars' and scope's (0x824BF888) and limp
     body's (0x824C7118) do not: nothing happens.
2. **Who calls it** (from the scripts): five places. `MrxUtil`'s teleport of
   a second hero, `MrxUtil`'s end of every teleport, the PMC garage's
   `_MoveCharacter` and the bounty verification pass 0; the sickbay
   (`MrxPlayer`) passes 80.
3. **Ours, before:** the call was queued and nothing read it. It also answered
   true for any object's guid.
4. **Difference:** after a teleport the view kept its old way instead of
   being put behind her.
5. **Correction:** `m2_game::script_camera` (`set_yaw`, `ScriptCamera::set_yaw`)
   and `Player::set_camera_yaw` in `crates/m2-alpha/src/player.rs`.
   - **Inferred:** that the camera's yaw and her facing here are the 360's.
     Both read the heading as the angle from +z towards +x (0x82855048,
     0x82855A28), as this crate does.
   - **Ours:** the port always knows where she is, so the case with no place
     has no counterpart.
   - **Ours:** a yaw alone does not make a scene's camera the one shown, as
     the port shows it only once a script has placed or aimed it.
6. **Verification:** `a_scripts_yaw_turns_the_camera_the_view_has` (m2-game),
   `a_scripts_yaw_turns_her_on_foot_camera_from_the_way_she_faces`,
   `a_scripts_yaw_leaves_her_other_cameras_alone` and
   `the_scripts_camera_yaw_puts_the_view_behind_her` (m2-alpha). No footage
   and no recording of the original was compared.
7. **Risk, and what is left:**
   - The sickbay's 80 comes before she is revived. While her body is limp the
     360 gives the view to the limp body's camera (0x824439A0), which ignores
     the message, and so does the port. Whether she is still limp then in the
     original is **Unknown**, so whether the 160 degrees are ever seen is too.
   - Riding as a passenger the port keeps its on-foot camera, so the message
     would turn it. Which camera the 360 has there is not traced. No script
     is known to call it then.
   - Play check: let the scripts teleport her (into or out of a faction HQ)
     after turning the view well away from the way she faces. She should
     appear with the view straight behind her.

## The turret camera's aim assist: not ported

Traced (recovered code, 0x824C9768, called by the turret camera's update
0x824C9198 between the stick's turn and the limits):

- It takes the thing under the player's view (the slot's +0x10C) and from it
  a person (0x824B99D0). It follows that person's place raised by a metre,
  eased (0x824BADF8).
- Its strength (0x824BAF70) goes by the distance, by how far off the view is
  (less, further off), by the stick, and by whether fire is held with rounds
  left. It eases to that.
- It only slows her own turn: the pitch's by a share, the yaw's by a pull
  toward the person no faster than `YawSpeed`. The pull can bring the turn to
  a stop, but never reverses it, speeds it up or turns the view by itself.

Not known, so nothing is ported:

- What makes a vehicle's rider count. The vehicle's riders are tested one by
  one against a box on the screen (0x824B96E0), and a rider only counts with
  two flags of the seat's record (store 0x83653E8C, bits 0x800000 and
  0x40000000) that no note names.
- Whom it takes: only those for whom 0x82457AE8 answers 0, the lowest of
  three bands of a value each player has for them (0x822F0A70). Probably how
  hostile they are (inferred); not read here.
- The strength with the stick pushed past a threshold and fire not held, at
  0x8380EE78: the program only reads it, so it looks like 0, but it was not
  checked in a running game.
- Which `CameraTurret` fields its distances and strengths are (+0x690 to
  +0x6A0 of the camera). They can be followed from the record's reader
  (0x823F0998) and the seat's camera maker (0x8243EAC0), but were not.
