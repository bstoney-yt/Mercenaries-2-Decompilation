# A Chopper rider's hands and bars move less than the original's (animation discrepancy, P2)

Refs issue 1758. Seen 2026-12-26 in pictures of the Chopper side by side with
the original in Xenia, the stick pushed fully left and right: the lean matched,
the hands and handlebars moved much less in ours. This follows
[motorbike-handlebars.md](motorbike-handlebars.md) (which value holds the
hands) and [player-aboard-steering.md](player-aboard-steering.md) (how the
front wheel turns).

**The scale cannot be settled from the notes, so what is drawn is unchanged.**
A log line now gives the values that could settle it. Neither the 360 program
nor the game's data was at hand; the addresses are from earlier rounds.

## Original

| What | Source | Level |
|---|---|---|
| The seat's `SteerSweep` clip is held at (angle + 45°) / 90°, the angle (the car's +0x84) held to 45° either way | 0x8229BC50 with the sweep flag, 0x822A6538 | Recovered code |
| What writes that +0x84, and on what scale | none | Unknown |
| Which bones turn for the fork and bars, how far, about which axis (`CarPhysTrack_*`, vtable 0x820EB880, is only named) | none | Unknown |
| What reads `SteerMaxVisualAngle` (`_CarPhysicsV2` +0x008) | none; its name suggests how far the drawn wheel turns | Unknown |
| A full push for a second: front wheel "27.0" from 21 km/h, "20.5" from 50 km/h | recorded in Xenia, 2026-12-26 | Measured, unit in doubt |

## How large the gap still is

The pictures of ours are from ad148000, before the steering changed. A picture
run then gave ours 21° against the original's 27°. The recorded rides, a full
push, with where each angle would hold the clip (0.5 is straight, 1 the end):

| Ride | Before | Now (headless) | Original as recorded |
|---|---|---|---|
| From 21 km/h | 15.9°, 0.68 | 18.9°, 0.71 | 27.0, 0.80 if degrees |
| From 50 km/h | 12.2°, 0.64 | 14.5°, 0.66 | 20.5, 0.73 if degrees |

So the steering change closed about a quarter of it (3.0 of 11.1°, 2.3 of
8.3°). By the number as recorded, our hands and bars still go 0.7 of the
original's way.

That number may not be degrees of wheel. 27.0° is 0.471 rad and 20.5° is 0.358.
Our wheel's **share of its lock** (the Chopper's `SteerMaxAngle`, 0.7 rad, was
read from the original's memory) is now 0.471 and 0.362. If the recording is
such a share, the wheel's real angles agree. **Inferred.**

## What could hold the clip

| Reading of +0x84 | Held at, full push from 21 km/h | Evidence |
|---|---|---|
| The front wheel's angle, radians (ours) | 0.71 | Inferred |
| The wheel's share of its lock, taken as radians | 0.80 | Inferred: the recorded number, if +0x84 is what was recorded. The notes don't say which value that was |
| That share times `SteerMaxVisualAngle` | not known: no note has the Chopper's value | A guess from the name |
| The stick | 1.0 | None; ours before PR 1789 |

Picking one by which looks nearest would be fitting, not a finding. The drawn
bars have the same question: ours turn by the wheel's angle.

## The share reading alone does not explain the pictures

Read by eye off the pictures, so rough: against the bike's own lean, the line
through the mirrors tips about 15° in the original on a full push and about 3°
in ours. The wheel's share for its angle, 1 / 0.7, makes 3° about 4°. The frames
are not at the same moment of the push, which may be part of it.

That does not rule scale out. The stick reading would hold the clip at 45°
where the wheel's angle has 18.9°, 2.4 times as far, and `SteerMaxVisualAngle`,
which may set how far the bars are drawn turned, has no known value here. So
the largest scale possible is not known.

Another candidate, beside the scale, is the **axis**. Ours turns the fork and bars about the
vertical through the axle. Seen from behind and above, bars turned by a small
angle about an axis leaning back by the fork's rake tip by angle × sin(camera's
downward pitch + rake), against angle × sin(pitch) about the vertical, and to
the side the original's do. With a 25° pitch and a 35° rake (both made up)
that is twice as much. **Inferred** from geometry only: no note says the original
uses the raked axis, so it is not changed.

## Ours

Nothing drawn and nothing in how a bike steers differs from before. Added, for
the log only (`crates/m2-alpha/src/bars.rs`):

- `bike hands:`, four times a second while she steers a bike whose seat
  sweeps: the stick, speed, wheel angle and its share of the lock, how far the
  bars are drawn turned, where the clip is held and where the share would hold
  it, how far the clip has her hands turned there, and `SteerMaxVisualAngle`.
- `bike data:` gives `SteerMaxVisualAngle` too.

If the clip's hands and the bars differ in that line, they are apart as drawn
now. That does not rule the scale out as the cause: the hands are read where
the clip is held, so another scale would move them.

## Verification

`a_stick_and_a_speed_hold_her_hands_and_the_bars_so_far` (the Chopper's
steering on a made-up bike, at a steady speed, so a little over the rides
above), `one_line_tells_what_her_hands_are_held_at`,
`the_hands_line_is_told_only_while_it_steers`.

**To settle it:** in the 360 program, find what writes the +0x84 that
0x8229BC50 reads, and read `CarPhysTrack_*` for the bones, axis and
`SteerMaxVisualAngle`. Or measure it in Xenia:

1. Check the unit of the value taken for the front wheel's angle, since the
   27.0 above is in doubt. Standing still on the Chopper, hold a full push until
   it stops rising. By the mapped rule (0x821A020C) an angle ends at the lock,
   0.7 rad (40°), and a share of the lock at 1.
2. Riding, record +0x84 and that value at the same moments, through the push and
   after letting go, and turn the value into radians by step 1.
3. Compare the two at each moment, by size: equal, +0x84 is the wheel's angle;
   the angle / 0.7, its share of the lock; another steady ratio, some other
   scale (perhaps `SteerMaxVisualAngle`); at its end at once, before the wheel
   has swung, the stick.

One reading of +0x84 alone settles nothing: 0.47 on a full push from 21 km/h is
the share if the wheel is at 18.9°, as ours, but the angle if it is at 27°.

**Play check:** sit on the Chopper and a sport bike, steer fully left and right
at about 20 and 50 km/h, and keep the lines starting `bike data:`,
`bike steering parts:`, `bike steer:` and `bike hands:`.

**Not covered:** the original's hands were not measured, nor any bike but the
Chopper.
