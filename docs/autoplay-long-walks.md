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

- `choose` asks `ride_for` when she is on foot and an outpost, a marked person
  or the place such a person is to stand at is over 120 m off (`RIDE_FOR`, the
  distance the other goals use). It gives the nearest empty vehicle within
  150 m and within half the way to the goal (`RIDE_SHARE`). She walks to its
  door and presses the use key, as before for other goals.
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
