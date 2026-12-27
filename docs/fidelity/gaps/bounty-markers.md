# Bounty markers stood at the foot of their building (P2)

Seen in play (from memory, 2026-12-24): blue triangles should mark bounties,
for example on the big red tower beside a hotel in Maracaibo (she stood at
about map 2290, 1344), and demolishing one should pay. The port showed
neither. Compared 2026-12-26 with the 360's scripts, layers and code; not yet
played.

1. **Original**:
   - A bounty is a script job (recovered data): a set of named things to
     demolish (`MrxTaskJobDestroySet`), people to verify
     (`MrxTaskJobVerifySet`), or a standing bounty on whatever has a label
     (`MrxTaskJobDestroyType`; only what the player destroys counts).
   - Its targets are optional objectives, so they have the scripts' secondary
     colour, a blue-green (51, 204, 153): `HUD_objective_destroy` in the
     world, `objective_destroy` on the radar, the destroy icon on the PDA's
     map. World markers show from 5 to 175 m. They are up as soon as the job
     is on, **tracked or not**; tracking keeps the radar blips on the rim.
     That this icon is the "blue triangle" is **inferred**: its picture was
     not looked at.
   - `OilJob008` has 13 buildings. The one nearest the report is
     `OilJob008b_Pristine_Objective 1` (0xf2770) at 2243.6, 1355.1, about
     48 m away. That it is the red tower is **inferred** from its place.
   - `OilJob008`, `OilJob004` and `OilJob011` come on once `OilCon002` is
     complete. Before that there is no marker.
   - Each `OilJob008` target pays its `_PerTarget` reward: $100,000 and
     standing with the oil company. Stock comes at 1, 3, 5, 8 and 13 targets.
   - A marker following an object stands on top of it (recovered code).
     `Marker.AddBlip` leaves the lift at -1 (0x8231AEE8, 0x823815D8). While
     it is not over 0, each update takes the height of the object's physics
     body for it, in the body's own space (0x82382578, 0x82182FF8). The blip
     list adds it to the object's place and the script's offset (0x82377FD8).
2. **Ours, before**: the 360's scripts, run without a window, put up all 13
   markers and radar blips untracked, with that colour and range; killing a
   target took its marker and blip away, counted it and paid $100,000. But
   `marker_views` (`m2-alpha` `mission.rs`) put the marker at the building's
   own place plus the script's height, which is 0 here.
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
6. **Verification**: `a_marker_stands_its_buildings_height_over_its_place`
   (`mission.rs`) and `a_statics_height_is_its_own_boxs` (`physics.rs`). In
   play, `mission: marker HUD_objective_destroy on "..."` says a marker is
   up, and `mission: marker ... raised ... m` how high it stands. Neither line
   means the job is not on.

## Not settled

- **People and vehicles.** The 360's rule covers them too. What the box comes
  to for a person's body is not known, and a vehicle's takes in all its
  bodies, where the port measures only the chassis. Their markers are
  unchanged.
- **The collision's height** is the port's own reading of the model. It was
  not measured against the 360's.
- **The standing gained**, in points, was not pinned down.
- **Label bounties** (`OilJob004`, `GurJob001`) came on but had no targets in
  the windowless run. Its data was only partly converted, so this shows
  nothing about the port.
