# Riders and seats: who rides in or on what

How the 360 program records which person sits in which seat of which
vehicle, and what the code that reads those records does: choosing a seat
and an entrance, claiming a seat, starting a hijack, the blocked-entrance test, the
rider's state, and the walks over everything riding on an object.
Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02). The component tables themselves are in
[components.md](components.md); the script side of seats (the `Vehicle`
library) is already ported in `crates/m2-game/src/vehicle_seats.rs`.

## Summary

- Seats are objects. **`SeatLink`** relates a seat to its vehicle;
  **`RiderLink`** relates a rider to its seat and keeps the rider's role,
  state and target. Both tables can be read either way (seat to vehicle
  or vehicle to its seats; rider to seat or seat to its rider).
- Three unnamed link tables complete the picture: an **attachment** table
  0x83656008 (40-byte records), a 296-byte table 0x83656084, and an
  **entrance** table 0x83656100 (entrance object to vehicle).
- An AI that wants a seat scores each usable entrance by distance,
  **claims** the seat with a score that a closer claimant can beat, and
  only then walks to it.
- The blocked-entrance test casts two lines, raised 1 m, from the person
  to the entrance and on to the seat; anything but the vehicle itself in
  the way blocks it.
- Many systems walk "everything riding on an object" recursively through
  `SeatLink`, `RiderLink`, the attachment tables and `EntranceLink`.

## The link tables (Traced)

| Table | Global | From, to | Record |
|---|---|---|---|
| `SeatLink` | 0x83653DF8 | seat, vehicle | 8 bytes; +4 the seat's name hash (`SeatLinkName`) |
| `RiderLink` | 0x836540FC | rider, seat | 12 bytes: +0 role, +4 state, +8 target |
| `EntranceToSeat` | 0x83653F88 | seat, its entrances | +0 entrance id, +4 bit 7: usable |
| `SeatToSeat` | 0x83654004 | seat, seats it can move to | 8 bytes |
| attachment | 0x83656008 | child, parent | 40 bytes: +0 the seat's name, +4 the rider, then a transform |
| (unnamed) | 0x83656084 | child, parent | 296 bytes |
| entrance | 0x83656100 | entrance object, vehicle | 8 bytes; +4 the entrance id |

Each link table keeps two indexes, so the same five helpers serve every
table: "parent of" (0x82156978, 0x8217DA80, 0x821873E8, 0x82226610, all
the same code), "child of" (0x82206BF8, the second index), "record of"
(0x8220B960, 0x8229F2F0), and "child with this key" (0x8229EF78,
0x8229F0E0, 0x82232C58). Named in Ghidra `Link_ParentOf`,
`Link_ChildOf`, `Link_RecordOf`, `Link_FindChildByKey`.

**The rider record.** Role +0: 0 rider, 1 hijacker (Traced: the hijack
start sets 1 on the hijacker; the AI's percept filter skips role 1). State +4: 0 idle;
4 is set when a hijack starts and 13 when a hijack event lands; the state
dispatcher 0x8229BB20 handles 1 to 13 and 15 (below). Target +8: the seat
a rider is headed for, or the hijacked rider. The script-facing names
(`Role` Rider/Hijacker/Cargo, `State` Idle/Entering/Exiting/Transferring)
cover only the low values; **Open:** the names of states 5 to 15.

## Seat types (Traced, 0x8229D688)

From the seat's `SeatParameters` word 0: bit 31 gives 4 (driver), bit 30
adds 2 (gunner), and a seat with neither bit and without bit 29 counts as
1 (passenger); bit 29 (cargo) alone gives 0. (Until 2026-12-15 this page
had 4 as cargo and 1 as driver; the scripts' `Role` masks, 0x8230CD20,
name them: `driver` 4, `gunner` 2, `passenger` 1.) The function returns the type masked by
its second argument, or 0 when nothing matches. 0x8229D760 picks, among a
vehicle's seats with no rider, the one with the **highest** such value
(with the mask all ones: driver, then gunner, then passenger). An `Enter`
goal picks by 0x8229D840 instead, which adds 1 / (d² + 1) for the distance
d to the seat's best entrance (`m2_engine::ai_board::pick_seat`).

## Choosing an entrance (Traced, 0x8229D388)

For a person and a seat, every entrance of the seat that is
usable (`EntranceToSeat` bit 7) and whose `EntranceParameters` flags lack
bits 31 and 29 is scored:

- score = 1 / (d² + 1), with d the distance from the person to the
  entrance point;
- when d is larger than r (r = 0.6 x the width of the vehicle's box along
  its first axis, 2.4 m for the default box of -2 to 2) but the entrance
  lies within r of the vehicle's position on the ground plane (x and z),
  the score is multiplied by 0.1. **Inferred:** this makes a person
  prefer an entrance on their own side over one reached across the
  vehicle.

The best score wins (starting from -1); the function returns its
entrance, its point and d².

## Claiming a seat (Traced, 0x8229C058)

An AI with no seat yet scores the seat it wants as 100 / (d² + 100) from
the entrance pick above, and writes a claim `(claimant, score, 20.0)` into
`RuntimeClaim` (0x83656D9C). An existing claim by someone else stands
unless the new score is at least as high. **Inferred:** 20.0 is the
claim's lifetime in seconds.

## Starting a hijack (Traced, 0x822A3098)

The function takes the hijacker, the rider being hijacked, the entrance,
and two more objects (**Open:** which; the vehicle and the seat fit). All
four must be scene objects of the right kind (flags +0x18 & 0xC = 8). The
game then raises the script event `StartHijack` with them. If a handler
accepts it:

- the hijacked rider's record gets state 4 and the entrance as its target;
- an attachment record (0x83656008) is written with the entrance's id and
  the hijacked rider;
- the hijacker's rider record becomes role 1, state 4, and 0x8229B478
  starts its side;
- a player on either side gets a 0x6B0-byte controller object of kind
  0x31DB4F50.

## The blocked-entrance test (Traced, 0x8229ADE8)

For a person and an entrance object: the seat behind the entrance is the
one that matches (0x8229A1C8) or, failing that or when the entrance is
flagged bit 31, a seat to hijack (0x8229A3C0). Then two line tests run:
from the person to the entrance point, and from the entrance point to the
seat's hardpoint. The seat point is raised by 1.0 m, and so are the
person's and the entrance's unless the person's model is of kind
0x614DB965. The entrance counts as **blocked** when either line hits
something other than the vehicle itself. Entrances flagged
`EntranceParameters` bit 27 skip the test (never blocked).

## The rider's state (Traced, 0x8229BB20)

Called for a rider to bring its current transition to an end:

| State | Action |
|---|---|
| 1, 6, 7, 12 | 0x822A0958 (rider, 0, 0) |
| 5, 8 | 0x822A0958 (rider, 0, 1) |
| 2, 9, 10, 13, 15 | 0x822A2648 (rider, 1, 0, 1, 0) |
| 11 | 0x822A2648 (rider, 1, 1, 0, 0) |
| 3 | 0x822A7198 |
| 4 (hijack) | 0x822A3758 |

Each handler ends by broadcasting a rider event on queue 0x831C2498
(the record's kind field): 1 hijack aborted, 3 entered, 7 exited,
9 seat switch refused, 10 seat switch started, 11 seat switched. The
kind numbers are Traced; what listeners do with them is Open.

## The state handlers (Traced)

**Finish entering, 0x822A0958 (rider, quiet, forced).** Clears the
record's role and state. If the target seat passes 0x8229DD28 and
`quiet` is 0, it sets the state to 7 and posts seat event 0xEE0B2021
(Inferred: a seat-entry animation that ends the step later). It turns
the character controller off unless the seat has flag 0x800000, posts
the mount change (0x8229B100, below), and adds the rider to the
attachment table 0x83656008 unless the seat has flag 0x20000000. It
then updates the vehicle's occupancy (0x8228CBF8). Unless the rider
rides on the outside (0x822A0760), it broadcasts event 3 with a
"forced" byte (set when `quiet` or `forced` is set). If the state is
still 0 it settles the rider (0x822A0C30), then syncs the in-vehicle
flag (0x8229B478) and refreshes the entrances.

**Settle in the seat, 0x822A0C30.** Hides the rider's model when the
seat's bit 0 is set (render record +0x10 bit 0). A rider that carries
another (0x83657304 flags +0x3C) starts that link (0x8225B9A8), or posts
0xCDB8A53D when flag 0x100 is set; otherwise a rider with a
0x83655848 behaviour starts it (0x8225BCC8). Riders on the outside go
to 0x822A1280 with its placement off; the rest to 0x8225DE88. Last, the
vehicle shares its weapons with the rider.

**Rides on the outside, 0x822A0760.** True when the seat has flag
0x40000000, or when the rider carries another and the seat's slot
(+4) is 0.

**Get out, 0x822A2648 (rider, notify, quiet, place, extra).** A rider
that is carrying another (flags 0x40 and 0x20) first takes that one
out the same way. The handler marks the rider's 0x8365808C record
(+0x1A bit 0x40), unlinks it (0x8229B6C8), and posts the mount change.
Unless a global "suppress" byte (+0x62 of 0x83134130) is set, it posts
an exit message (kind 4, 1.0) to each of the seat's `ControllerTurret`
rows (0x836532C4), and
event 0xF6834DA2 when `notify` is set. With `place` set, it tests
whether the rider's current spot is clear (0x8229A8D8, radius 0.6); if
not, it puts the rider at an exit point (0x822A13D0). With `quiet` set
it posts 0x0D1579B5 to the AI queue. It then resets the vehicle's
controls (0x8229EA68), updates occupancy, broadcasts event 7, syncs the
in-vehicle flag and refreshes the entrances. A rider leaving a seat
with flag 0x40000000, 0x20000000 or 0x4000000 takes the vehicle's
velocity (vehicle vtable +0x4C read, rider vtable +0x90 write). The
weapons are shared back last.

**Unlink, 0x8229B6C8.** Drops the rider from `RiderLink` and the
attachment table. For a character controller (type 1) it clears its
"held" byte (+0x224) unless the rider still carries another, and turns
the controller back on unless the seat has flag 0x800000. Seat flag
0x1000000 calls 0x8229E500. Finally, for the player outside a cutscene
(+0x1A bit 0x20 clear) it resets the camera offset (0x82246A08).

**Is the spot clear, 0x8229A8D8.** A standing capsule (radius 0.4,
from 0.4 up to 1.8 m) is tested at the spot, ignoring the rider and
the vehicle; any other hit means not clear. Before that, a spot whose
feet are more than the given height (0.6 m, 0x82B7C0E8) under the
terrain at that x and z (0x82194E20) is not clear, whatever is there. When asked, it also casts
down for the ground. If that ground is a vehicle (body type 6), eight
level rays 1,000 m out at 45° steps check what surrounds it, and a
spot hemmed in all round counts as not clear (Inferred: the rider is
standing on a vehicle).

**Put at an exit point, 0x822A13D0.** It asks the vehicle's exit-point
search (0x8239F440) for a place, plus its direction times a distance.
It moves the rider there, setting the controller's position and facing
and turning it on. With `notify` set it posts 0xF6834DA2 (the same exit event) and starts the
rider's landing state (0x82287350). With no exit point it falls back to
0x822A1650.

**Switch seats, 0x822A6FF0 (rider, seat, now).** The request.
It refuses with event 9 if the rider is not seated, the seat is
taken, or the rider is mid-step (state not 0). Otherwise it sets
state 3 with the seat as target and broadcasts event 10. Unless `now`
is set, a rider with an animation component (0x83657B94) posts
0x13C2C767 and the switch finishes when the clip does (state 3 above).
Otherwise it switches at once.

**Finish the switch, 0x822A7198.** It removes the old `RiderLink` row and
inserts one for the target seat, then rewrites the attachment row with
the new seat. It updates the hide flag when the seats' bit 0 differ,
and turns the controller off or on when their 0x800000 flags differ.
It resets the vehicle controls, refreshes the entrances and broadcasts
event 11.

**Abort a hijack, 0x822A3758.** Runs only when the rider has no record
or is in role 1. It walks the seat's riders: the hijacker's attachment
rows on the vehicle are removed, and other riders still in role 0 have
their state and target cleared. The controller is snapped to the
rider's current position and facing, and its "held" byte cleared. It
broadcasts event 1. Lua `Vehicle.HijackAbort` (0x823479B0) calls it.

**Helpers.** 0x8229B100 posts a mount change (kind 3 when entering, 4
when leaving) to each weapon of the seat's `ControllerTurret` rows that the vehicle
also lists (0x83652054, 0x83651844). 0x8229B478 sets
render record +0x270 to "not in a vehicle". 0x8229EA68 posts input
reset 0x6C5F1491 to the three vehicle control queues. 0x8228CBF8 scans
the vehicle's seats for driver and passenger occupancy and stores the
two flags (0x8228C730, kind 8).

## Other readers (Traced in outline; details marked)

| Function | Name | What it does |
|---|---|---|
| 0x822A4C38 | `Rider_SetSeat` | Drops every rider record naming this rider and adds a new one (role 0, the given state and target). |
| 0x8229CD10 | `Seat_IsTaken` | A rider sits in it, or another rider of the vehicle is headed for it (0x8229CBB8, `Seat_IsTargeted`). |
| 0x8229CE80 | `Seat_IsBeingHijacked` | Some rider record on it has role 1. |
| 0x8229C638 | `Rider_SeatToMoveTo` | The seat a rider can move to (`SeatToSeat`) whose name matches. |
| 0x8229A648, 0x8229A7D8, 0x8229A1C8, 0x8229A3C0, 0x822A6A90 | `Entrance_*` | From an entrance object to its seat, and whether it is free or must be hijacked. |
| 0x8229E040 | `Vehicle_RefreshEntrances` | Rebuilds each entrance's usable bit (`RuntimeEntrance` 0x836583A0) from who sits where and the seats' bits 25 and 26. |
| 0x8229E5C8 | `Vehicle_ShareWeapons` | Groups the vehicle's seat weapons (`ControllerWeapon`) by kind, up to 8 kinds of 8, and gives each group to the seat a player sits in, else to the weapon with the highest third word. |
| 0x823FA280 | `Vehicle_CoupleWeapons` | `WeaponCoupling`: points each coupled weapon at its leader; coupling kind 1 also gets `RuntimeAlternatingFire`. |
| 0x822A4E70, 0x822A5150 | `Rider_FollowSeat` | **Inferred:** keep a rider on its seat point as the vehicle moves, or move it to a nearer seat (both rewrite the attachment record and may call `Rider_SetSeat`). |
| 0x822A5820 | `Rider_OnHijackEvent` | Reacts to animation events during a hijack: sets state 13, calls 0x822A1280, or takes the rider out of hibernation. **Inferred:** the hijack's animation cues. |
| 0x82230B78 | `Object_KillWithRiders` | With no health record: unlinks a rider from its seat and attachment, or flags a non-rider's scene record (+0x1A bit 7); then repeats for up to 64 objects attached to it. **Inferred:** removing an object takes what rides on it along. |
| 0x82236B30 | `Vehicle_RidersFeel` | Sets every rider's feeling toward a given object (`Mind_SetFeelingToward`). **Inferred:** the attacker. |
| 0x82262AE0 | `Vehicle_KeepPopulation` | Sets AI flag 0x20 and an `RtPopHint` record on a vehicle and its riders. **Inferred:** keeps them from the population's despawning. |
| 0x822FB2C0 | `Ai_BoardWhenStopped` | When a vehicle is almost still (speed² under 1.0), posts a get-in goal (kind 5) for its free seats. |
| 0x822ED040 | `Vehicle_ListSeats` | Seats with rider, name and type bits, for the AI. |
| 0x822ED930 | `Ai_PerceptSkipsHijacker` | The AI ignores riders with role 1. |
| 0x822EE6D8 | `Ai_PickVehicleWeapons` | An AI gunner's weapons (up to 4). |
| 0x822F0AE8 | `Vehicle_NearestGunnerOrCargo` | The closest rider in a gunner or cargo seat. |
| 0x82444518 | `Ride_MakeCamera` | Riding camera by the vehicle's controller (car, tank, helicopter, light vehicle, boat, ladder, else a plain one built by 0x8242E108/0x82430480). |
| 0x82470080, 0x82470160, 0x82470278 | `Ride_Info`, `Seat_ByIndex`, `Seat_Index` | A rider's state, seat, vehicle and seat number (seats sorted by name; 15 means none). |
| 0x824705E0 | `Seat_CanEnter` | No other rider of the seat is mid-transition (states other than 0 and 4) and nobody is headed for it. |
| 0x8244C8A8, 0x8244CC10, 0x8245C9A0, 0x8245CC98, 0x824B9428 | `Ride_Walk*` | Walk an object and everything riding in or on it (seats, riders, both attachment tables, entrances). |
| 0x822F79F8 | `Links_SetMode` | Sets one mode (1 or 3) on the nine link and scene tables at once. |
| 0x82299688 | `PgSysRider_Init` | Sets up the rider system (`PgSysRider`) and hooks the rider table's changes. |

The rest are named by system and not described here yet:

- Player while riding: 0x8242B1E0 `Player_RideInput`, 0x8242BD40
  `Player_RideUpdate`, 0x822A3C48 `Rider_InputFlags`, 0x8246C918
  `Player_RideAim`, 0x8246D048 `Player_RideAimUpdate`, 0x8246F6E8
  `Player_UseKeyRide`, 0x82432838 `Player_SeatFromEntrance`, 0x822F7B30
  `Player_RideSnapshot`.
- Camera: 0x8242E108, 0x82430480 (riding camera constructors), 0x82440798,
  0x82441790. (0x82440CB8, once listed here, is `PlayerSlot_GatherPickups`,
  see [kit.md](kit.md).)
- Co-op and network: 0x8245A410, 0x8245B220 (`SafeExit`), 0x82457CA8,
  0x82473C30, 0x824B2360, 0x824B2760, 0x824B38D8, 0x824B96E0, 0x824B99D0.
- Small readers: 0x8220A3F8, 0x8223E6F8 (seat by name), 0x822439C0,
  0x8224A848, 0x82261CE8, 0x822BC8A8, 0x822EC8C8, 0x822FACE8, 0x82353030,
  0x82353200, 0x824010C0, 0x824A5138, 0x8229C140, 0x822A6810, 0x82470160
  (seat by number), 0x82278FB0 (hibernation's hooks on the link tables),
  0x82278E40 (`Hib_FindRoot`, which climbs the same links to the root).

## Compared with the port

The port's use key takes the **nearest** entrance (`crates/m2-alpha/src/hijack.rs`).
For AI riders the 360 scores entrances (1 / (d² + 1), the far-side 0.1
factor) and claims seats (100 / (d² + 100), 20.0); the port has no seat
claims. Not ported yet; both are listed in the port checklist sent with
this page.

Where the port places people in hijacks, exits and as passengers, and what
is still open there, is in
[gaps/people-placed-round-vehicles.md](gaps/people-placed-round-vehicles.md).

What happens to a seat or entrance record given twice, and which one stands, is
in [gaps/entrance-to-seat-records.md](gaps/entrance-to-seat-records.md).

## Open

- The names of rider states 5 to 15, and what listeners of rider events
  1 to 11 do.
- What 0x8229DD28 tests before an entry animation, and 0x822A1650 (the
  exit fallback).
- What the 296-byte link table 0x83656084 holds.
- What the 0.1 far-side factor's distance is measured from exactly
  (the code uses the vehicle's position as given by 0x82184598).
