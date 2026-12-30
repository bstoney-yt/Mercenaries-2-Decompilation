# "Take Raven" is offered, and the use key does nothing

Functional bug · fixed in code, **not yet play checked**. Playtest of
2026-12-29, item 28: behind a UP Raven with a gunner in the bed. Refs #1740.

## What the original does

It offers nothing there: neither the gunner nor the vehicle can be taken by
the bed while he is aboard.

| Step | Original | Level |
|---|---|---|
| The entrance | the nearest one offered (0x82299E48). One that gives no seat is not passed over for another | Recovered code |
| Its seat | the first free one she may use (0x8229A1C8), else one flagged hijackable whose rider is of another faction (0x8229A3C0; the flag is `SeatParameters` bit 26) | Recovered code |
| No seat | no prompt (0x82432F68, through 0x82299D68) and no getting in (0x8229F440) | Recovered code |
| The Raven's bed (the ten templates with its shown name: `EXT`, 0x800063D8, and its variants) | one entrance leads to the gunner's seat 0x80006C72 and to no other. She may use that seat, but it is **not hijackable** | Recovered data, the 360's `vz.wad` |
| The bed with nobody in it | the gunner's seat is free, worded "Use" | Recovered code, 0x82432498 |

The driver's seat is one she may use and is hijackable, so the Raven itself is
taken at the driver's door.

## Ours

The use key followed these rules, and found no seat. The prompt did not ask:
an entrance without a seat was worded as if it gave the driver's, and with
somebody friendly or neutral aboard that is "Take". Now it offers nothing
there (`approach`, `crates/m2-alpha/src/game.rs`). This is one rule for every
vehicle, so other entrances that give no seat lose their empty prompt too:
the Raven's rear doors, whose seats she may not use, are such.

## Not established

That Brendan stood at the bed's entrance is **Inferred** from "behind" and
from the wording. No log of that evening was at hand. A press of the use key
there writes `seat: the ...'s entrance gives her no seat:` with each seat's
rider and `hijackable`. If a blocked entrance was the cause, it says `use: the
entrance is blocked` instead; that prompt stays, and the original's prompt
does not ask it either (0x82432F68; only the press does, 0x824333E0).

The player's own (PC) template data was not read.

## Still different, not changed

A seat to hijack must be one she may use in the original (0x8229CD70, asked
by 0x8229A3C0). The port does not ask, so somebody in one of the Raven's rear
seats can be taken out there, and "Take" shows. Already recorded in
[entrance-to-seat-records.md](entrance-to-seat-records.md).

## Checks

- `a_manned_guns_entrance_offers_nothing` (`game.rs`), on a made-up jeep.
- Play check: stand behind a UP Raven with a gunner in the bed: no prompt. At
  the driver's door: "Take Raven", and E takes it. At an empty gun: "Use".
