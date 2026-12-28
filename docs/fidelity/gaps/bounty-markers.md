# Bounty markers stood at the foot of their building (P2)

Seen in play (from memory, 2026-12-24): blue triangles should mark bounties,
for example on the big red tower beside a hotel in Maracaibo (she stood at
about map 2290, 1344), and demolishing one should pay. The port showed
neither. Compared 2026-12-27 with the 360's scripts, layers and code; not yet
played.

Scripts are named by archive and name hash, with the source lines their
compiled code carries.

1. **Original**:

   | What it does | Evidence |
   |---|---|
   | A bounty is a script job: named things to demolish (`MrxTaskJobDestroySet`), or a standing bounty on whatever has a label (`MrxTaskJobDestroyType`). Both make a destroy objective flagged as a bounty; a set of people to verify (`MrxTaskJobVerifySet`) makes a verify objective so flagged | Recovered data: vz_2e87d736 80-88, vz_243b2a0e 28-35, vz_99128d95 94-100 |
   | In a label bounty only what the player destroys counts: the class leaves it to each job, and all six jobs of it ask for it | Recovered data: vz_243b2a0e 36, 61; vz_039fe0ca 57, vz_15164f2c 46, vz_2fd00da3 50, vz_addc0cf0 29, vz_cbe23a55 38, vz_fcc80c78 32 |
   | A job's objectives are optional ones, whose targets have the scripts' secondary colour, a blue-green (51, 204, 153) | Recovered data: vz_fff7ef44 494-499, vz_517a1910 816 and 1385, vz_a8395434 1158-1159 |
   | A destroy target's world icon is `HUD_objective_destroy` | Recovered data: vz_f5549eba 108 |
   | A target's world marker shows from 5 to 175 m unless its job says otherwise; its offset is 0, or 2 m for a person or a bare location | Recovered data: vz_517a1910 818-824, 849-860 |
   | The marker is up whether the job is tracked or not: putting it up does not ask. Tracking sets only the radar blip's "sticky" (kept on the rim), pulses it and prints a message | Recovered data: vz_517a1910 815-863, 1011, 1167-1184; vz_fff7ef44 478-480 |
   | `OilJob008` has 13 buildings, among them `OilJob008b_Pristine_Objective 1` | Recovered data: vz_84d1dcec, one each from 96 on, that one at 97 |
   | That one is entity 0xf2770 at 2243.6, 1355.1, about 48 m from where she stood | Recovered data: its record in layer `vz_state_oiljob008_b_pristine`; the distance is worked out |
   | It is the red tower | **Inferred**, from its place alone |
   | `OilJob004`, `OilJob008` and `OilJob011` come on once `OilCon002` is complete; before that they have no marker | Recovered data: vz_ce4166ed 994-996 |
   | Each target of a set pays its job's `_PerTarget` reward. `OilJob008`'s is $100,000 and 25 standing with the oil company | Recovered data: vz_fff7ef44 253; vz_52513895 1345-1353, amounts at 16 and 44 |
   | `OilJob008` also gives stock or support at 1, 3, 5, 8 and 13 targets | Recovered data: vz_a998325d 869-873, vz_52513895 1354-1388 |
   | A marker following an object stands on top of it. `Marker.AddBlip` leaves the lift at -1; while it is not over 0, each update takes the height of the object's physics body for it, in the body's own space; the blip list adds it to the object's place and the script's offset | Recovered code: 0x8231AEE8, 0x823815D8; 0x82382578, 0x82182FF8; 0x82377FD8 |
   | The destroy icon is the "blue triangle" | **Inferred**: its picture was not looked at |

2. **Ours, before**: the 360's scripts, run without a window, put up all 13
   markers and radar blips untracked, with that colour and range; killing a
   target took its marker and blip away, counted it and paid $100,000. But
   `marker_views` (`m2-alpha` `mission.rs`) put the marker at the building's
   own place plus the script's offset, which is 0 here.
3. **Difference**: the marker was at the building's foot, not on its top.
   [hud-markers.md](../hud-markers.md) has the lift in its record table, but
   does not list it as missing in the port.
4. **Likely cause of the report**: **Unknown**. The marker at the foot is one.
   `OilCon002` not yet complete is another, and would show nothing in the
   original either. No pay follows if the building cannot be brought down
   (looked at separately).
5. **Correction**: a marker on a building or fixed prop is raised by the
   height of its collision (`lift_markers`), once that is there, and keeps it.
   This holds for every script marker on one, not only bounties. The teleport
   cheat still goes to the foot (the cheat is the port's own).
6. **Verification**: `a_tick_raises_the_markers_on_buildings_alone`
   (`mission.rs`) goes from the scripts' call through the tick to the HUD's
   view, with hand-made boxes: a layer's prop and one of the island's own
   buildings are raised, a vehicle and a person are not.
   `a_marker_stands_its_buildings_height_over_its_place` (`mission.rs`) and
   `a_statics_height_is_its_own_boxs` (`physics.rs`) cover the parts. In play,
   `mission: marker HUD_objective_destroy on "..."` says a marker is up, and
   `mission: marker ... raised ... m` how high it stands. Neither line means
   the job is not on. The first without the second means the port found no
   collision for the target.

## Not settled

- **Whether the 13 targets get collision in the port**, and so are raised.
  No run with the game's own models was made. The height is looked up for a
  layer's prop (`StaticKey::Entity`) and for a building of the island's own
  (`StaticKey::Object`), not for one that stands only in a merged batch
  (`StaticKey::Member`): its marker stays at the foot.
- **People and vehicles.** The 360's rule covers them too. What the box comes
  to for a person's body is not known, and a vehicle's takes in all its
  bodies, where the port measures only the chassis. Their markers are
  unchanged.
- **The collision's height** is the port's own reading of the model. It was
  not measured against the 360's.
- **Label bounties** (`OilJob004`, `GurJob001`) came on but had no targets in
  the windowless run. Its data was only partly converted, so this shows
  nothing about the port.
