# The hijack camera's log

For issue #1742 (the camera during a hijack). A log to lay beside a recorded
run of the original. **It changes no behaviour**, and nothing here says the
port's camera is right. Evidence levels are those of
[the fidelity README](../README.md). The log itself is the port's own
(invented), and so is most of the camera it tells of:
[hijack-camera.md](hijack-camera.md) says what is known of the original's.

## Turning it on

`m2-alpha --hijack-camera-log`, with any other arguments. It is off without the
flag. It is taken wherever `--tank-camera-log` is: on the command line, or on
one line of a `--scenes` file, for that scene alone. Given alone it starts the
whole game, as no arguments do. The lines go to standard error with the rest of
the log.

## The line

```
hijack frame: time=12.5000 stage=2 action=ClimbUp eye=1.000,12.250,-3.000 look=1.500,11.000,0.500 chest=1.500,11.250,0.750 vehicle=1.000,10.000,7.000 rot=0.00000,0.70711,0.00000,0.70711
```

(Made-up numbers and action.) One line, always with these fields in this order,
separated by single spaces. Places are world metres, y up.

| Field | Unit | What it is |
|---|---|---|
| `time` | seconds | The game's clock: the physics' own (`Physics::time`), as in the tank camera's log |
| `stage` | count | How many actions the hijack's scripts have given her so far: 1 at her first, 0 before it |
| `action` | name | The action that began the stage, as the scripts name it; spaces are written `_`. `none` before her first |
| `eye` | metres, x,y,z | Where the camera is, after the clearance's eased pull |
| `look` | metres, x,y,z | The point it looks at, which follows her chest eased. It is on the middle line of the view |
| `chest` | metres, x,y,z | Her chest: 0.35 m over her pelvis as her clip has it, or 1.3 m over her feet without a model (both heights invented) |
| `vehicle` | metres, x,y,z | The origin of the vehicle she hijacks |
| `rot` | none | The vehicle's rotation, a unit quaternion x,y,z,w with w not negative. No turn faces +z |

## When there is a line

- One for each of the game's frames, 60 a second, from the one the hijack starts
  in to the last before it is done or has failed. The frame it ends in has none.
- A paused game, or photo mode, runs no frames, so it has no lines. While the game waits for
  the world to stream in, frames run and `time` stands still.
- None for a frame in which the vehicle is missing from the physics: the
  hijack's camera does not run then.
- With the developer's free camera flying, the lines go on and tell of the
  hijack's camera, not of the one in the picture. The shake put on the picture,
  and a scene's view shown instead, are not in them either.
- Hidden by the scripts (in through the hatch), she still has a `chest`, where
  her clip has it.
- **Not covered:** PmcCon004's hijack of Solano's Mi35, which plays in the
  contract's own scripts (`ridehijack.rs`). The port has no hijack camera there
  to tell of.

The older `hijack camera:` lines, a few for each stage, are written with the
flag or without it, as before.

## What it lets a comparison check

With the original's camera, her place and the vehicle's recorded in the same
hijack: how far the camera is from her and from which side, against the
vehicle's heading too; what it looks at; where it cuts or swings; and which
stage each of these falls in. The stage's count is the port's own, so stages are
best matched by the action's name.

## Tests

On made-up data. `hijack.rs`:
`the_camera_log_has_a_line_each_frame_and_changes_nothing` (80 frames with the
log on and off, compared to the last bit) and
`the_camera_log_has_no_line_outside_a_hijack` (before it, and after it is done
or has failed). `hijack_camera_log.rs`: `a_line_holds_every_field_in_its_place`
and `the_line_tells_the_camera_as_it_was_left`. `main.rs`:
`the_hijack_camera_log_is_off_unless_asked_and_changes_no_launch`. Not run with
the game's data.
