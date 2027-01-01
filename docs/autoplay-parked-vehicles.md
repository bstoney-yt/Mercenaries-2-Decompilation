# The bot takes the empty vehicles the map and its spawners parked

Seen on the night run of 2026-12-28 (`bf71552c`), one run a contract: the
playtest bot walked long ways past empty cars in 12 contracts, one of them
(JetCon001) weakly. The cause was still there on main `358f93363`.

## The cause

A vehicle the map or one of its spawners parks has a spot and no script id
(`guid: None`, `scene.rs`, `Loaded::WorldVehicle`). Every rule by which the bot
looks for a ride asked for that id. The use key does not
(`can_get_into` and `usable` in `game.rs`).

## What changed

All in `crates/m2-alpha/src/autoplay.rs`. Bot behaviour, invented.

- `takeable`: a vehicle without an id counts too when nobody is in it, it is on
  wheels or tracks, the port isn't driving it (traffic, or one after a foe) and
  no pursuit sent it. The older rules still refuse wrecks, boats, helicopters,
  what can't be got into, what stands in water and what she gave up.
- For a place or a thing to blow up over 120 m off, when `ride_near` finds
  nothing she now asks `ride_for`, as for outposts and persons: the nearest
  within 150 m and half the way. So an empty scripts' vehicle she has driven
  before is also gone back to from up to 150 m for these, not 40 m.
- One the map parked is left at once when the way on foot to its door ends over
  5 m short (`DOOR_SHORT`, invented), or when she is at its door and it stands
  over 4 m higher or lower (`UNDER_BY`, invented). Before, she would have
  hopped or stood there up to 90 s.
- One someone else gets into while she walks to it is let go.

- An outpost up to 1000 m off is still walked to, past a parked car as past the
  scripts' (`OUTPOST_ON_FOOT`, `docs/autoplay-long-walks.md`). The two new
  calls of `ride_for`, for a place and a thing to blow up, keep 120 m.

## Not changed

- At a place where nothing happens she still gets into a scripts' vehicle only.
  That rule is for a vehicle they brought her, and with parked cars she would
  get in and out of any car by a place she waits at.
- Traffic cars are passed by, also when their driver has left them.
- Whether a way on foot exists is known only once she sets out, not when she
  picks the vehicle. A car 25 m off or nearer behind a wall is still found out
  by the older rules (no headway, then left).

## The original

No behaviour of the game changes. The bot is this project's test tool and has
no counterpart in the original; its distances are invented. That a player may
take such a vehicle rests on recovered code: the use key looks through the
vehicles' entrances (0x82440F30, `docs/fidelity/gaps/entrance-to-seat-records.md`).
That nothing there asks for a script id is read from the port, not from the 360.
