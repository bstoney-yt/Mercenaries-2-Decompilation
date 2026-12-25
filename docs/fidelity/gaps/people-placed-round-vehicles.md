# People placed wrongly round vehicles (Functional bug, P1)

Added 2026-12-25 for the play test of 2026-12-24. Refs #1740. The traced
seat and entrance code is in [riders.md](../riders.md). Numbers are the
vehicle's space in metres: x left, y up, z ahead.

There is **no one shared offset**. Two mistakes repeat: a place taken from
the wrong part of the vehicle, and a fallback clip taken for a real one.
None of this has been seen working in the game yet.

## The crewman in a hijack, metres from his hatch

- **Original:** the hijack's start (0x822A3098) links the hijacked rider
  with the entrance's id, in the table placed by hardpoints (0x83656008).
  Recovered code. That this means the entrance link's `Hardpoint` is
  Inferred.
- **Ours, before:** his clips were moved so that the pelvis in his struggle
  loop met the hatch. The M113 and the bank truck have no such loop; the
  tables fell back on the standing idle `9d886544`, cut in another space.
- **Evidence** (the play log), his pelvis in the middle of a clip:

  | Vehicle | First clip | Seated, by the seat | Along the vehicle, after the old move |
  |---|---|---|---|
  | M113 | 0.75, 1.92, -1.92 | 0.72, 2.53, 1.05 | -1.08, hatch at 0.77 |
  | Bank truck | 0.58, 1.16, 3.52 | 0.56, 1.17, 0.43 | 4.81, hatch at 1.22 |
  | Scorpion 90 (own loop) | 0.38, 1.75, -4.24 | 0.41, 2.47, -1.67 | -1.87, hatch at -1.97 |

  Across, he is already within 0.03 of the seat. Only the way along is off,
  by a different amount on each.
- **Correction:** `m2_engine::hijack::crew_fit` and `crew_frame`. The
  entrance's hardpoint places him when it agrees within 1 m with the
  vehicle's own fit; else the fit does: the hatch where the loop is the
  vehicle's own (as before, fitted to footage on two tanks), otherwise his
  first clip at the driver's seat. The fits are Inferred, the limits
  Invented. It is worked out once a hijack; with a loop of his own he waits,
  undrawn, until the vehicle's clip has been searched for the hatch, or his
  second clip starts (`awaits_hatch`).
- Also found: the entrance field we called its point is `DoorName`
  (0xA8413DF8, matched by hash), so it names a door, not a place.

## "Her feet 3.23 m over the hull"

A fault of the log line. It worked from the vehicle's origin, while her
clips play at the driver's seat, and its sign was reversed. It now uses her
real place, negative below the hull's top. Her own placing is **unchanged**:
nothing in the log shows it wrong.

## Getting out: floating over the vehicle

- **Original:** she is put at the entrance for the exit clip (0x822A2298).
  Recovered code.
- **Ours, before:** at the entrance, but at the *seat's* height. Entrances
  are on the ground; the seat is 0.86 up on the Alouette III (the "3 feet")
  and 1.54 on the M113. Cars' seats are at 0, which hid it.
- **Correction:** `seat_aim::boarding_origin` takes the entrance's height.

## Out of a helicopter: 7.5 m to the side

- **Original:** the spot she is at is kept if clear, the vehicle left out,
  and the ground under it is looked at (0x8229A8D8). Recovered code.
- **Ours, before:** a spot inside the model's box counted as on the vehicle.
  A helicopter's box takes in its rotor, so a spot 1.52 from the middle did.
- **Correction:** `game::on_vehicle` looks for the vehicle's body under her.
- **Left:** the capsule test against other things at the clip's end, and
  `exit_way`, which still uses the box for exits without clips (ditching).

## The contact's helicopter

- **Ours, before:** aboard she stood at the model's origin, and could get in
  only within 4 m of it.
- **Correction:** she sits in a passenger's seat at its hardpoint with the
  tables' seated clip, gets out at that seat's exit, and is also offered it
  by the seat's own entrances (`UseDistance` + 1 m, 0x82440F30). The 4 m
  reach is kept as well. She has no getting-in clip there.
- Her seat is the first free passenger's (Inferred, as for the scripts'
  riders), picked once and kept until she gets out, whoever else comes or
  goes. With none free she shares one (Invented).
- Riders the scripts seat after her take the next free seat but hers
  (`flights::next_passenger`). Counting the riders alone gave them hers.
  With none free they share with another rider, not her (Invented). Before
  the helicopter's model is in, its seats aren't known and the count stands.
- The scripts taking her out (`Command::ExitVehicle`) use the same exit.
- **Changed by being seated:** no weapon is drawn in her hands, so none
  fires, aims or is thrown (Inferred; C4, support and the PDA still work),
  and hits no longer stagger or knock her down, as in any other seat. This
  is for that ride only (`game::trigger_allowed`): at a vehicle's wheel or
  its guns she is seated too, and there the trigger fires its weapons.
- **Unproven:** which seat the 360 gives her, and that the UH-1's data has a
  usable passenger seat. The log says which seat and lists the entrances.

## The soldier behind the mounted gun (not fixed)

He is put by the same rule as other seated people (seat hardpoint and seat
idle clip). The log has no line for this gun, so the cause is **Unknown**.
Now logged when someone sits on a prop: seat, pelvis, hands, and the gun's
node nearest the hands.

## Verification

These fail with the old rules and pass now, all on made-up data:
`a_hijacked_crewman_plays_at_his_seat_on_every_kind_of_vehicle`,
`an_exit_clip_starts_at_its_entrances_height_not_the_seats`,
`under_a_rotor_is_not_on_the_helicopter`,
`a_passenger_boards_by_the_doors_and_sits_in_the_seat`,
`one_more_passenger_takes_a_free_seat`,
`she_keeps_her_seat_as_other_riders_come_and_go`,
`seated_as_a_passenger_she_fires_nothing`,
`seated_at_the_wheel_or_a_gun_she_fires_the_vehicles_weapons`,
`riders_are_not_put_in_the_seat_kept_for_her`,
`riders_seated_after_her_leave_her_seat`,
`a_crewman_with_his_own_loop_waits_for_the_hatch`.

**Play check:** hijack two armoured vehicles and the bank truck; get in and
out of an M113, a tank and a helicopter; ride in the contact's helicopter, pull the
trigger there, and stay aboard while riders get out (she must not move);
fire from a driver's seat (a tank's cannon and machine gun) and a gunner's
seat; look at a manned gun. Log lines to keep: `hijack: the crewman's clips placed
by`, `boarding: ... played from`, `mission: aboard`, `rider: ... on prop
model`.
