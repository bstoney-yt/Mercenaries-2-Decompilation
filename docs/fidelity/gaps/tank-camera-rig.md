# A tank's camera sat too low and turned too fast (issue 1550)

Refs #1550. In the scene tank-view (ChiCon009's ZBD2000 standing still, its
view tipped up, down, round and up) the port's camera differed from the
original's in every ride, and so it did in tank-villa (the same tank at the
edge of the villa's patio, its camera out over the drop). Evidence levels are
those of [the fidelity README](../README.md). The player's report at the villa,
a view from under the floor, is **not** shown to come from this.

## Original (recovered code, unless marked)

- **The record.** A seat's `CameraTank` is read by 0x823F0C18, which names its
  fields. 0x8243EAC0 hands them to the camera's constructor 0x824C8500. When a
  field is missing the reader takes a scale as 1 and an offset as 0.
- **The rig** (0x824C86E0). With `t` the view pitch's share of the way from
  `MinPitch` to `MaxPitch`, both about the hull's own pitch along the view:
  - the point it turns about is the vehicle's origin plus `FocusOffset` turned
    with the hull, raised straight up by `FocusOffsetYAtMaxPitch` x `t`;
  - the eye is `CameraOffset` behind it, scaled by
    `CameraOffsetScaleAtMinPitch` at `t` = 0 and `CameraOffsetScaleAtMaxPitch`
    at `t` = 1, with a quadratic blend through the unscaled distance.
  - The turret ring is not in it.
- **The turning speed** is the seat's `YawSpeed` x 30 radians a second at full
  stick (0x824C86E0). The camera is picked by the seat's records alone, a
  `CameraTank` first (0x8243EAC0), however the vehicle drives.
- **The ZBD2000** (the disc's template database): distance 10.5 m, focus 2.8 m
  up and 0.5 m back, `FocusOffsetYAtMaxPitch` 0, both scales 1, `YawSpeed`
  0.04, so 68.75 degrees a second at most. It has a tank's physics record.

The look sensitivity is not the reason for the turning speed: it was 50 on both
sides, and 0x824C86E0 does not read it.

## Ours, before

1. The port did not know the name of the field with hash `2afa6ae4` and took it
   as a fixed height over the turret ring. The hash is that of
   `FocusOffsetYAtMaxPitch`. `FocusOffset` and the two scales were not read.
2. The port drives the ZBD2000 on its wheels as a car, and picked the stick's
   look by how it drives: the car camera's 2 radians a second (114.6 degrees),
   with the car's easing.

## Against the recorded original

Xenia, 2026-12-27; the port before the change is commit 9c3bd18a. Heights are
over the vehicle's origin, distances on the level. "Now, in a test" is the rig
alone, with no clearance.

**On level ground** (tank-view, 6 rides of the original, 5 of the port):

| | Original, recorded | Port before, recorded | Port now, in a test |
|---|---|---|---|
| Height at rest | 4.89 m | 4.05 m | 4.89 m |
| Distance at rest | 10.74 m | 11.26 m | 10.74 m |
| Height, fully down | 8.03 m | 7.16 m | 8.03 m |
| Distance, fully down | 9.56 m | 10.10 m | 9.56 m |
| Fastest turn | 66 deg/s | 115 deg/s | 68.75 deg/s |

The last column's places agree within 2 cm, with the hull 0.02 rad nose down. That tilt
is **inferred**: both of the original's pitch limits were recorded that much
under the record's. No number was fitted. The original's 66 is a little under
68.75; why (the easing not finished, or how it was timed) is not settled.

Not in the table, for the clearance pulls the camera in there: the distance
fully up (8.80 against 6.98 m) and the lowest point while tipping up (0.13
against -0.43 m). The eye it is pulled in from was about 0.85 m too low and now
is not.

**At the villa's edge** (tank-villa, 5 rides each):

| | Original, recorded | Port before, recorded | Port now, in a test |
|---|---|---|---|
| Height at rest | 4.87 m (sd 0.03) | 4.04 m | 4.89 m |
| Distance at rest | 10.77 m | 11.28 m | 10.77 m |
| Height, fully down | 7.91 m | 7.05 m | 7.91 m |
| Distance, fully down | 9.65 m | 10.17 m | 9.65 m |
| Height, fully up, settled | -0.21 m | 0.85 m | -0.21 m |
| Distance, fully up | 10.53 m | 4.64 m | 10.53 m |
| Lowest point while tipping up | -0.21 m | -0.72 m | not tested |
| Fastest turn | 66 deg/s | 114 deg/s | as above |

The test's hull leans 0.0085 rad nose down here, **inferred** the same way. So
fully up the original's camera hung where its rig puts it, with nothing pulling
it in, while the port's was pulled in to less than half the distance. Whether
the port's clearance still pulls it in from the new place is not known: the
test has no villa in it.

**Neither scene has been run again on the changed port.**

## Correction

- `m2_engine::pad_camera::TankRig` and `Player::chase`: the rig above, for every
  seat with a `CameraTank`.
- `crate::drive_controls::tank_look`: the tank look goes by the driver's seat's
  camera, also in a vehicle that drives on wheels. On the pad it brings that
  camera's inertia, its give at the pitch limits and its line-up on A, X and R3.
- **A driver whose vehicle has the camera only for a gunner or a passenger**
  (a LAV III): the port gives them that seat's rig, as it did before, so their
  camera has **moved** to the new rule too. **Invented**, before and now: the
  original picks by seat, and which camera it gives that driver was not looked
  up. The look stays a car's on wheels. For the gunner's own seat the new
  place is the original's rule.
- The camera's easing (0.875 and 0.95 kept a sixtieth) is as it was, as the
  owner chose on 2026-12-18. A view tipped up fast can still dip under the
  ground for a moment. In the M1A2 at ChiCon001 the original was recorded doing
  so too, by 0.26 m, so no floor was added.

## Left as it was

- **Where the clearance starts from.** [camera.md](../camera.md) has it 1.5 m
  over the rider in a tank. 0x824BDE40 reads the place of the camera's own
  object (+0x14, here the vehicle) and goes 1.5 m up from there, once a rider
  is found. The ZBD2000 was not recorded doing that: fully up its eye was
  0.41 m high and 8.80 m off. Pulled along its own view, as from a point where
  that line meets the vehicle's box, it is 0.41 m high there; pulled toward
  1.5 m over the origin it would be 0.17 m (worked out by hand).
  Why no rider counted is **Unknown**. The port already uses the box for the
  ZBD2000.
- **The hold on an obstacle struck before** (+0x4D0..+0x4DC): not ported.
- **The ZBD2000 drives as a car** in the port, by its model's wheels, though its
  data has a tank's physics. Other vehicles may do so too. On the keys its view
  therefore still lines up behind it while W or S is held.
- **A seat with a turret camera of its own** (`CameraTurret`) on a vehicle with
  a `CameraTank` sits where it did, over the turret ring (**invented**).

## Verification

- `a_tank_camera_sits_where_the_original_s_was_recorded` (both tables),
  `a_tank_camera_rises_and_comes_nearer_as_it_tips_up` (`player.rs`),
  `a_wheeled_one_with_a_tank_camera_looks_round_by_its_seat`
  (`drive_controls.rs`): all three fail with the old rig and look put back.
- `a_tank_camera_hears_the_pad_alike_on_wheels_and_on_tracks`
  (`drive_controls.rs`): the inertia, the limit and the line-up.
- `a_tank_rig_goes_by_the_view_s_share_of_its_pitch` (`pad_camera.rs`) and
  `a_tank_camera_is_read_with_what_its_pitch_scales` (`tuning.rs`).
- Not covered: the changed port in either scene, backing up to the villa's
  edge, its upper terrace, driving, reversing, slopes, other tanks in play. The
  port reads the PC game's data; that its `CameraTank` numbers are the disc's
  was not checked.
- Play check: drive the tank at the villa, back it against walls and tip the
  view fully up. Look round in a ZBD2000 and an M1A2, also up and
  down, and check that the crosshair and the gun still suit the new height.
