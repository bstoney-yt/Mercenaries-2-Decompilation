# PmcCon001: the bot runs out of time around "Hijack tank"

Night run of 2026-12-28 on main `bf71552c`. She died once at 241.6 s, began
again at 253.3 s and reached the 1500 s limit 18 s after the tank's hijack.
**The cause is in the bot:** it went after dropped weapons and ammunition for
402 s of the second try's 1247 s. No change of the port since December 26 is
shown to have caused it.

## Where the time went

Seconds by the bot's logged goal, each counted until the next goal line.

| Stretch | Length | Pickups | Fights | Marked targets, ways, vehicles |
|---|---|---|---|---|
| First try, to the villa | 160 | 0 | 0 | 160 |
| First try, to its restart | 59 | 0 | 57 | 2 |
| Entourage 1 | 123 | 8 | 95 | 20 |
| Entourage 2 | 227 | **153** | 63 | 11 |
| Entourage 3 to 5 | 273 | 54 | 44 | 175 |
| Front courtyard | 118 | 7 | 29 | 81 |
| Inside the villa | 93 | 13 | 33 | 47 |
| Hijack tank | 395 | **167** | 97 | 131 |

Hijack tank, step by step:

- 1086.6 s: the objective starts. She stands at (2619.7, -970.0); the tank
  stops about 10 s later at (2617.7, -965.1), some 5 m from there.
- 1086.6 to 1360.0 s: she sets off for a dead soldier's gun 89 m away, then
  others 114, 66 and 164 m away. The fights on the way are part of the detour.
- 1360.0 to 1462.8 s: she walks back, 251 m by the way planned, and is stuck
  outside the building the tank stands in until she hops.
- 1462.8 to 1481.7 s: the hijack itself, 19 s. It is not what took the time.

## Three faults in the bot

All in `crates/m2-alpha/src/autoplay.rs`.

1. **The tank did not count as something to do** (`choose`). With something to
   destroy or a place to deliver to marked, she fetches pickups within 30 m
   (`BUSY_NEAR`), otherwise within 250 m (`OPEN_NEAR`). The tank's marker is an
   `action` one, which was not in that list. It is now.
2. **Long walks were for nothing** (`take`). A pickup that doesn't come is left
   after 10 s (`TAKE_AT`), counted from setting out. One farther off than 10 s'
   walk was given up the moment she arrived, before the key was pressed: 9 of
   the 10 left with "doesn't come with the key" in this run. The time is now
   counted while she stands in reach.
3. **Two pickups by turns** (`choose`). From 439.7 to 515.0 s she changed between
   two grenades 5.6 m off about every 7.5 s. Each change began the 25 s count
   to a hop anew, so it came only at 540.0 s. She now keeps to the one she set out for
   unless another is 2 m nearer (`KEEP_PICKUP_BY`).

The tests are `a_tank_to_hijack_comes_before_far_pickups`,
`a_pickup_a_long_walk_off_is_still_taken` and
`she_keeps_to_the_pickup_she_set_out_for`. All three fail with the three faults put back.

## Not a change since December 26

- The pickup rules of faults 1 and 2 are from October (`cd4ccd90`,
  2026-10-20). The changes to the bot between `96d0e755` (night of December 26)
  and `bf71552c` do not touch them.
- Fault 2 shows in logs of earlier nights too: OilCon003 on December 25 (9 of 9
  pickups left so) and 26 (10 of 10).
- The contract always ran close to the limit: 22.7, 24.7 and 22.3 of 25.0
  minutes on December 24, 25 and 26. On December 23 it ran out of time as well,
  on the same commit that finished it on December 24.
- The first try's death cost 253 s. That alone is more than was to spare on any
  of the three nights that finished.

## Not explained

- The logs of the nights that finished were not kept, so how long the hijack
  objective took on them is not known.
- Why she died in the first try was not looked into.
- Why no way was found into the tank's building from 1400 s on. The log names
  the building's wall in front of her as she hops; whether a player finds a way
  in there was not checked.
- One pickup (841.6 s) stayed out of reach while she stood over it for 10 s: it
  lay about 0.7 m lower. The bot measures reach flat, the game in three
  dimensions (`flights::in_reach`). Left as it is.

## The original

No behaviour of the game changes. The bot is this project's test tool and has
no counterpart in the original; its 30 m, 10 s and 2 m are invented.
