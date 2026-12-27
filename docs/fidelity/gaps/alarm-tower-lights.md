# Alarm towers: the lights (visual discrepancy, P2)

The light half of issue 1756. In play on 2026-12-24 raised alarm towers showed
steady red lights that did not move. The siren half is
[alarm-towers.md](alarm-towers.md). Changed 2026-12-26 from the script, the
360 program's listings and the port's code; no game files were at hand and it
has not been played.

## Original

| What | Source | Level |
|---|---|---|
| As a tower wakes, its script puts `LightFront` off | `Alarm` script (0xBE65FDD0), `OnActivate`'s wait for "awake" | Recovered data |
| Raised, it puts `LightFront` on, then `CtrlRotation` on; lowered, both off. The mute after 60 s touches only the siren | the same, `AlarmActivated`, `AlarmDeactivated`, `MuteAlarm` | Recovered data |
| `LightFront` is kind 3 and `CtrlRotation` kind 4 of `VehiclePart` records | `Vehicle.SetParts` 0x82348AF8 | Recovered code |
| Kind 3 shows or hides the record's node and all under it | 0x82276610, 0x821C4380, 0x821C41C8 | Recovered code |
| Kind 4 sets or clears the on bit of each local rotation track whose `Name` is the record's name word (that word is not a node here) | 0x82276828 | Recovered code |
| The track comes from a `BoneCtrlLocalRotation` record: `ControlledBone`, `LocalAxis`, `RotationSpeed` (default 3.1415927), `RotationAcceleration` and `RotationDeceleration` (0) | 0x823E9778, 0x82418E40 | Recovered code |
| It starts off, at angle 0; at speed 0 if both rates are set, else at full speed | 0x82418E40 | Recovered code |
| The bone turns from its own pose by the track's angle about the axis | 0x82412E60 (its set-up; the rest is vector code) | Recovered code |
| A gun with such a barrel fires only once its track is on and its present speed has reached `RotationSpeed` | 0x8227F958 | Recovered code |
| The track's step: the speed climbs and falls at the two rates, the angle gains speed x time, so the speed is radians a second | none read: the function is not in the listings | Inferred, from the fields, the start and the gun's test |
| A track without both rates turns at full speed while on, and stops where it is when off | none read | Inferred |
| Each tower's nodes, bone, axis and speed | the player's own data, not seen here | Unknown until logged |

So a raised tower's light turns because the script switches on a bone
controller. It is not a flash, a material animation or an effect.

## Port before

- `Vehicle.SetParts` was dropped for towers, so the lamp's node was drawn
  whether the alarm was on or off, and nothing turned it.
- [turrets-and-lights.md](../turrets-and-lights.md) maps the lamp switch
  (0x82276610) for a driver's lamps only; its kind 4 was not noted.
- [animation-tables-and-bone-tracks.md](../animation-tables-and-bone-tracks.md)
  maps the local rotation track and lists it as not ported.

## Port now

`m2_engine::bone_spin` holds the lamp nodes and the turning bones, and
`Props::switch_part` keeps them for each shown tower. The lamp shows only while
its script has it on, and the bone turns while `CtrlRotation` is on, by the
values in the tower's own record.

Limits:

- Only templates with an `Alarm` are switched. Other props whose scripts call
  `Vehicle.SetParts` (the helipads' and garage's `LightFront`) are as before.
- Towers in the static layers are placed without running their scripts, so
  their lamps are as before.
- A wrecked tower is drawn as its wreck, with nothing switched.
- Lamps the layers place near a tower (`LightObject`) burn steadily, as
  before. Whether any belongs to a tower's light is not known.

## The log line

The `lights:` part of `alarm tower:` now names, for each part asked for, the
lamp's node, or the bone with its speed, axis and rates.

- `not in the model`: the model has no such node, so nothing shows or turns.
- `no bone controller named X`: the template has no record of that name, so
  nothing turns.
- `hidden by the model itself`: hidden until the script shows it.

The siren named in that line is the first cue asked for on the tower. The
script cues a short `fol_bldg_alarm_activate` first and the siren,
`fol_alarm_bldg_01`, second, so the line tells of the wrong one. Not changed
here: it is the siren half.

## Verification

Made-up data only: the three tests in `bone_spin.rs`,
`a_towers_switched_parts_wait_for_it_and_go_with_it` (`props.rs`) and the tests
in `alarm_log.rs`. Reading the two records out of a layer has no test.

## Play check

By day and again by night, find an outpost with an alarm tower. Before the
alarm its red light should be out. Raise the alarm and stand near: the light
should come on and turn. Lower it: the light should go out. Keep the
`alarm tower:` lines. If the original can be compared, time ten turns of the
light in both, which settles the inferred step.
