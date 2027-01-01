# The bot walks long ways with an empty vehicle beside it

Night run of 2026-12-28 on main `bf71552c`; the code was the same on
`c02867c6`. PirCon052 and GurCon005 both ran out of their 1500 s. **The cause
is in the bot:** for an outpost to take or a person to shoot it never looked for
a vehicle, however far off they were.

## Was a vehicle to be had?

Yes, in both. Counted are vehicles the log puts in place without a crew, by
where they were put, against where she was every 15 s.

- PirCon052: she set out for the outpost, 1.6 km off, at 72 s and reached it at
  about 1430 s. An empty M151 jeep stood 27 m from where she set out, two more
  within 90 m. On the first try, at the same spot, she did set out for an M151
  there, for a thing to blow up: that goal looks for a vehicle.
- GurCon005: she went on foot to the fourth target, 3.3 km off, from 345 to
  about 1100 s. No empty vehicle is known within 150 m of the start of that
  way. On it, from 710 s, empty ones stood 24 to 60 m from her more than once
  (EXT, M151, Austin).

That they still stood there, whole, as she passed is inferred: the log says
where a vehicle is put, not each time it is moved.

## What changed

All in `crates/m2-alpha/src/autoplay.rs`.

- `choose` asks `ride_for` when she is on foot and a marked person or the
  place such a person is to stand at is over 120 m off (`RIDE_FOR`, the
  distance the other goals use), or an outpost over 1000 m
  (`OUTPOST_ON_FOOT`; at first 120 m too, see below). It gives the nearest
  empty vehicle within 150 m and within half the way to the goal
  (`RIDE_SHARE`). She walks to its door and presses the use key, as before for
  other goals.
- She gets out within 15 m of an outpost's flag and within 40 m of a person, now
  measured across the ground: by the straight distance she would sit below a
  flag or a person high above for good. Where the person is not there yet she
  gets out too, and keeps to that until she is out, also if she rolls on past.
- A thing to blow up is left to the straight distance, as before.
- A vehicle she got out of for want of headway is not taken again for these
  goals, or she would get in and out of it by turns. The next vehicle put in
  its slot is another one and may be taken.
- Boats, helicopters, crewed or wrecked vehicles, ones in the water, with goods
  on them or outside the scripts' bounds are not taken.

Goals that already looked for a vehicle keep their own rule (`ride_near`).

The tests are `a_far_outpost_is_driven_to_in_an_empty_vehicle_by_her`,
`a_far_person_to_shoot_is_driven_to_and_got_out_by`,
`by_a_high_place_with_nobody_there_she_gets_out_once`,
`below_a_high_target_she_gets_out_for_a_person_only`,
`only_a_person_to_shoot_is_waited_for_on_foot`,
`a_vehicle_in_a_stalled_ones_slot_is_taken_to_a_far_outpost` and a case in
`she_gets_out_of_her_vehicle_by_an_outposts_flag`.

## Outposts up to 1000 m off are walked to again (2026-12-31)

With 120 m for outposts too, she drove to ChiCon050's, 655 m off, and died on
all three tries in both nights on `9086e9b0` (12-30: 510, 704 and 899 s;
12-31: 161, 409 and 608 s). In the two nights on the code before it whose logs
were read (12-28 and 12-29) she walked there and finished on the first try.
**The cause is in the bot.** On all six tries she took the client's own empty
truck, 45 m from the start:

- On three (12-30's first, 12-31's first and third) she drove into Chinese
  soldiers about 15 s after the contract began, and the Chinese fought her for
  120 s. On 12-30's first try she later killed soldiers she had called in to
  take the outpost.
- On three (12-30's second and third, 12-31's first) she got out 15 m
  from the flag, the truck stopped 5 to 6 m from it and blew up 3 to 4 m from
  her: on two tries by the very grenade that hurt her, on 12-30's third a few
  seconds after one, by what is not established. The grenade took 31 to 36 of
  her 100 health and the truck 42 to 46 more.
- On 12-31's second neither happened. The VZ Scorpion's machine gun took 124.

The same Scorpion took 198 on 12-29, over a longer time, and she finished with
6 health left. So the contract stays a close thing on foot too. Its hits per
second near the flag were 0.28 on 12-29 and 0.17 to 0.32 on four of the bad
tries, but 0.57 and 1.05 on 12-31's second and third. Whether that is chance
or a change is not established.

Driving saved little: on foot she was by the outpost 74 s after the contract
began, both nights. Driving she got out there after 49, 74, 123 and 142 s; on
the other two tries the truck was wrecked on the way.

1000 m is invented. Every outpost the read logs name is at most 928 m
(PirCon051) or at least 1397 m off (GurCon052) when she first sets out, so
PirCon052's (1.6 km) is still driven to. Setting out again on the way she can
be nearer: see the next section.

Not changed: at an outpost farther off she still gets out within 15 m of the
flag, the vehicle by it, and still takes a client's vehicle.

## On foot again on the way to a far outpost (2027-01-01)

The 1000 m rule alone had her walk the rest whenever she got out, or lost her
vehicle, within 1000 m of an outpost that was far at first. In PirCon052 on
12-28 that place exists: she fought a soldier 624 s in and set out again
at 629 s, 923 m from the flag. The way on from there took her some 800 s.

Were empty vehicles there? Yes. Between about 570 and 598 s the log puts five
VZ vehicles with no driver aboard near that place:

| Vehicle | From her |
|---|---|
| M151 Softtop (`0x10fe55`) | 97 m |
| M35 (Cargo) (`0x10fe53`) | 125 m |
| M35 (Cargo) (`0x10fe56`) | 129 m |
| M151 Softtop (`0x10fe54`) | 138 m |
| M151 Softtop (`0x10fc8e`) | 194 m, too far |

Two more M151, 24 and 26 m off, had a driver. The five have script ids, so she
could take them before `docs/autoplay-parked-vehicles.md` too. That they
still stood there, whole, at 629 s is inferred.

So an outpost that was over 1000 m off when she set out for it is now driven to
from 120 m on (`Autoplay::far_outpost`), as before the 1000 m rule. One that
never was so far is walked to as before (ChiCon050's 655 m, ChiCon051's 848 m,
AllCon050's 854 m, PirCon051's 928 m). How long the drive takes there is not
known: on foot the way by road led her far round.

The test is `on_foot_again_on_the_way_to_a_far_outpost_she_drives_on`.

## Not changed

- No vehicle is ordered through support for a long way. With empty ones
  standing by it was not needed here.
- Cars with a driver are not taken for these goals, though a player can.
- The way by road to PirCon052's outpost led her far round, to places
  farther from the outpost than her start. Why was not looked into.
- In GurCon005 she set out on foot at 1236 s for a thing to blow up 1.3 km off,
  a goal that does look for a vehicle, with an empty EXT put in place some 35 m
  from her way earlier. Why it was not taken is not known.

## The original

No behaviour of the game changes. The bot is this project's test tool and has
no counterpart in the original; its distances are invented.
