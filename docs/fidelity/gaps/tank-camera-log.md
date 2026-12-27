# The tank camera's log

For issue #1550 (the camera drops under the villa's floor in the tank). A log
to lay beside a recorded run of the original. **It changes no behaviour**, and
nothing here says the fault is found or fixed. Evidence levels are those of
[the fidelity README](../README.md). The log itself is the port's own
(invented).

## Turning it on

`m2-alpha --tank-camera-log`, with any other arguments. It is off without the
flag. A script asks for it the same way: on the command line it starts the game
with, or on one line of a `--scenes` file, for that scene alone. Given alone it
starts the whole game, as no arguments do.

The lines go to standard error with the rest of the log. Off, it costs one test
of a flag a step. On, it costs one ray and one written line a step.

## The line

```
tank camera: time=12.5000 eye=1.000,12.250,-3.000 look=1.500,11.000,8.000 tank=1.000,10.000,7.000 rot=0.00000,0.70711,0.00000,0.70711 floor=9.875
```

(Made-up numbers.) One line, always with these fields in this order, separated
by single spaces. Places are world metres, y up.

| Field | What it is |
|---|---|
| `time` | The game's clock, seconds: the physics' own (`Physics::time`). It stands while the game is paused |
| `eye` | Where the camera is, x,y,z, after the clearance's eased pull |
| `look` | The point it looks at: on the middle line of its view, as far ahead as its rig stands behind its target. While nothing pulls the camera in, that is the rig's target. When it is pulled in, the target can be off that line, and `look` minus `eye` is still the way it looks |
| `tank` | The tank's origin, x,y,z |
| `rot` | The tank's rotation, a unit quaternion x,y,z,w with w not negative. No turn faces +z |
| `floor` | The height (y) of the first fixed surface straight down from `eye`, within 1,000 m, or the word `none` when there is none |

**Reading `floor`.** It is the floor *under* the camera. With the camera under
the villa's floor it is therefore not that floor, but whatever lies below, or
`none`. The dip shows as `eye` lower than the floor told on the lines before
it, or than the tank's own y on level ground. Fixed surfaces are terrain,
buildings and placed objects; vehicles, people, loose things and leaves are
passed through. The exception is a vehicle the port holds in place, such as one
far off whose ground has streamed out (`Physics::hold_vehicle`): it counts as
fixed. An eye inside a solid (not a mesh) reads its own height.

## When there is a line

- One for each of the game's steps, 60 a second of game time, not one for each
  picture drawn: a fast display draws a step more than once. The state is the
  one at the step's end, before the scripts run.
- While she sits in any seat of a tank: a vehicle of the kind `tank`, or one
  whose data gives it a `CameraTank` (an APC may have one).
- None while the game is paused, while the scripts hold it for streaming, or
  while the developer's free camera flies.
- It tells of her own camera in the seat. The shake put on the picture, and a
  scene's, the satellite's or photo mode's view shown instead, are not in it.
- The step she sits down in can still show the camera she had on foot, with
  `look` 1 m ahead.

## Where the port differs from the mapped notes

The notes are [camera.md](../camera.md), "Clearance" and "Looking while
steering", and the camera's row in [coverage.md](../../coverage.md), which rates
the system ported. The original's side below is taken from them; the 360 program
was not read again. None of this was changed.

| | The 360, by the notes | The port |
|---|---|---|
| Easing of the pull | 0.875 of the gap kept a sixtieth pulling in, 0.95 letting out (0x824BDE40; recovered code) | The same (`camera_clear.rs` `ease`). The owner chose on 2026-12-18 to keep it: not a fault |
| Hold on an obstacle struck before | +0x4D0..+0x4DC (recovered code, not read in detail) | Not ported (`camera_clear.rs`, "Not ported") |
| Where the clearance sweeps from | In a tank, 1.5 m over the rider (0x824BDD50, 0x824BDE40; recovered code) | With her drawn in her seat, 1.5 m over the tank's origin, not her seat. With her hidden under a hatch, from the tank's box (`player.rs` `keep_chase_clear`) |
| How fast the view turns | The right stick, at the seat's speeds and inertias (0x824C86E0; recovered code) | The stick as ported (`pad_camera.rs` `TankLook`). The mouse, which the 360 does not have, can turn it any amount in one step (invented; [look-while-steering.md](look-while-steering.md)) |

Whether any of these is the villa's fault is unknown. No run of the original
aboard a tank there has been compared yet.

## What it lets a comparison check

With the original's camera recorded on the same ground, at the same places:

- how high the eye is over the floor, how far it goes under, and for how long;
- how far the eye is behind and over the tank, and how it eases;
- which way the camera looks against the tank's heading, tilt and roll;
- how fast the view turns, and the tank's own speed and turning.

It can't show which surface stopped the camera, or the pull and the near plane
as numbers of their own.

## Tests

On made-up data, `crates/m2-alpha/src/tank_camera_log.rs`:
`a_line_holds_every_field_in_its_place` (the format, and `none`),
`a_ride_tells_the_floor_and_when_there_is_none`,
`the_camera_moves_the_same_with_the_log_on_and_off` (150 frames of a driven
tank, compared to the last bit) and `only_a_tank_has_lines`. In `main.rs`:
`the_tank_camera_log_is_off_unless_asked_and_changes_no_launch` and
`the_tank_camera_and_traffic_logs_can_be_asked_for_together` (the flag beside
`--traffic-log`). Not run with the game's data.
