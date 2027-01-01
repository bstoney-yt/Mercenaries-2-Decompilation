# `ObjectProximity` hands its callback a list, also for one object (functional bug, P2)

Playtest item 29: the UP soldier of The Devastator (OilCon021) got up from his
chair but never turned to the player. Changed 2026-12-31 from the 360 program's
decompiled text, the scripts and the port's code. **Not played yet.**

## Original

| What | Source | Level |
|---|---|---|
| The test pushes each object that holds (once each); the event then packs all of them into one table and passes that | 0x823538A0, 0x82353440, 0x82353ED0 → 0x82309A70, which makes a table (0x827DFCC8) and sets each value by its number (0x827DFFC8) | Recovered code |
| So it is a list for one guid and for `Player.GetAnyCharacter()` too. Nothing on that way looks at what the event was made with | the same | Recovered code |
| `Pg.GetAllGuidsByName`, whose answer the scripts use as a list, is built by the same helper | 0x82334448 | Recovered code |
| The list comes after the callback's own data, whose values are unpacked | 0x82309000 | Recovered code |
| OilCon021 keeps that value as she comes within 4 m, gives `Exit`, and then `Face` with its first entry as the target, again every 4 s | vz_6de0c204, lines 269-337 | Recovered data |

## Port before

A label, a filter and `"hero"` gave a list, one guid the bare guid. OilCon021's
`KeepFacing` stopped with "attempt to index a userdata value" before it gave
`Face`. An earlier version of `script-event-kinds.md` said the original passes
"one value each"; that was a wrong reading of 0x82309A70 and is corrected there.

## Port now

Always a list (`crates/m2-game/src/events.rs`).

## The scripts it reaches

All 643 script assets of the 360 `vz.wad` were searched: 46 name the event.
With a guid as the subject, these read the value:

- **OilCon021** (vz_6de0c204): `KeepFacing` (line 304), and `SpottedDevastator`
  (lines 608-638), which stopped in the same way as she came within 4 m of the
  truck: it looks at the first entry's labels to pick whose lines are spoken.
- **PirCon004** (vz_2346544e): `VZChase` (line 621) asks for the driver of the
  first entry, the car that is to chase her, 7 s after it came near.
- `vz_674eef10` (stay in an area) hands the value on as the subject of its
  next event. A list is a subject too, in the original (0x82308A20) and here.
  It also compares it with the two players' characters, which a list never
  equals.
- The gates (vz_6d4f9301, line 226) take both: a bare guid comes from
  `ObjectDeath`.

The others read a filter's or `"hero"`'s list, which has not changed, or do not
read the value.

## Seen beside it

After `Face` is done he steps back towards the spot he was placed at when that
is over 1 m off (the return of 0x822B1BD0, as before this change), and turns
off her by it for about a second. The script's next `Face`, 4 s on, puts him
right. Whether the original's man steps back there was not looked at.

## Play check

Start The Devastator and walk up to the UP soldier: he sits, gets up at about
4 m, turns to you, and Talk is offered. Then go up to the Devastator itself:
your own character should speak on finding it. In PirCon004 an army car that
comes near the organ truck should give chase.
