# The on-foot chase camera (360)

What the 360 code shows of her chase camera on foot. The ports are noted
where they landed. Everything here is research; no code or data from the
program is committed.

## The camera and its modes

- Her `Human` player state (0x82443718) makes the chase camera (class
  0x820F0290, built by 0x824C2ED0) and the limp-body camera (0x820EC978).
- The player's modes are `PgPlayerHumanMode`, `PgPlayerEnterSeatMode`,
  `PgPlayerSeatedMode`, `PgPlayerModeMinigame`, `PgPlayerBinocularsMode`
  and `PgPlayerPDAMapMode`.
- The human mode (0x82443AC8) answers the seat-entering message (kind 2,
  unless the vehicle's flag 0x40000000 holds it) by switching to the
  enter-seat mode (0x82443D00). That mode builds the seat's own camera from
  the vehicle's records (0x8243EAC0: the tank seat's camera, table 0x83652FE8;
  the helicopter's, 0x83652EF0; the car preset's link, 0x83652E74; the turret
  camera, 0x83652F6C). The
  seated mode (0x824440B0) keeps the same camera. **Inferred:**
  a hijack is an entering, so its camera is the seat's from the start (#923).
  The hijack script's (`MrxActionHijack`) focus, blurred past 6 m, speaks
  against that; which camera a hijack has is open:
  [gaps/hijack-camera.md](gaps/hijack-camera.md).

## The rig

- The update is 0x824C5520. The camera keeps a yaw (+0x608) and a 0..1
  pitch share (+0x60C). Its place and its focus are each a quadratic blend
  (de Casteljau, 0x824B95D0) of three of its six rig points (+0x708..+0x74C)
  by the share, set at her place and turned by the yaw plus a half turn.
- The points ease to their stance's table, keeping 0.85 of the gap each
  sixtieth (0x824C3158 → 0x824C64B0 → 0x824BB050). Ported: #920 (place),
  #924 (easing).
- The tables are (up, back), place three then focus three:
  - **Standing**, 0x82DE6D7C: (3.5, 1.4) (2.1, 3.0) (0.5, 1.25);
    (2, 0) (1.5, 0) (2, 0).
  - **Aimed in** (the camera's +0x7CD), 0x82DE6DC4: (2.8, 1.25)
    (1.75, 3.0) (0.7, 0.9); (1.85, -0.2) (1.75, 0) (1.8, 0). Every height
    is lowered 0.3, or 0.5 when table 0x83657B94's record names kind
    0xC8886020.

### Parked: the other rig sets

0x824C3158 picks three more sets from the character's controller record
(table 0x83657B94: the record whose +0x170 picks the swim speeds, 4 or 5
for swimming, in 0x82179350). Which states these sets belong to is not
established, so the port leaves them out.

- +0x414 is the character body's shape index, written by its shape swap
  0x8217C870 (from 0x82178110: the stance +0x158 gives shape 0, 1 or 2;
  a requested shape +0x244 when +0x240 is set; 6 is let go to 0 by
  0x821796D8). Which shape is 3, and who requests it, is not traced (the
  alpha's notes call it a sneak flag in `ai.rs` and crouched in
  `binocular_camera.rs`; neither is established).
- +0x314: no direct byte store to it in 0x82000000..0x82600000 (only
  stack stores); it is likely filled from data. Not found.

- **A**: place (3.75, 1.5625) (1.25, 6.25) (-1.5, 2.75); look
  (-1.25, -2.1875) (3.75, -1.5625) (3.75, -1.5625). Used when the record's
  +0x314 byte is set and the linked record at +0x2F0 has +0x170 = 0, or
  when +0x170 = 2 for more than 5 frames with +0x2F4 and +0x314 set.
- **B**, 0x82DE6E0C: place (1.95, 1.5) (0.8, 3.75) (0.45, 1.5); look
  (0.5, 0) (0.5, 0) (2.2, 0). Used when +0x414 = 3, or when a flag of
  table 0x83657C10's record is set.
- **C**: place (4, 4) (1, 8) (-2, 4); look (0, 0) (1, 0) (2, 0). Used
  when she has a `RiderLink` record (0x836540FC, `riders.md`) whose state
  (+4) is 0, idle: she sits in a seat at rest. It is the last choice,
  after A, B and the swim test, and only while the controller found in
  0x836571D4 reports kind 1 and +0x7CD is clear. Which seats leave her
  on this camera, rather than a vehicle or turret one, is not traced.

## The stick

See `crates/m2-engine/src/pad_camera.rs`: the dead zone, the curves, the
inertia, the extra rate and the sensitivity presets (0x8285A770,
0x824C5200, 0x824C2DD0, 0x824C2C18, 0x824C6270).

## Auto-look

- The target (0x824C42E0) is chosen among the other people. It must be one
  whose point 0.875 m up is within the view (dot over 0.95), on screen
  (0x824C4150) and with a clear line from the eye; the one nearest the
  middle wins.
- The lock (0x824C4B70) is taken as she aims in. Each axis's pull is held
  to 1 less the stick's size on that axis. Past 2 m, with the pitch pull
  over 0.5, the share is set so the view passes through the target
  (0x824C2A38). Within 5 degrees, the yaw turns onto it by the yaw pull.
- The yaw pull (+0x974) is 1 only when the target's body (the physics
  proxy, its vfunc +0x4C velocity) moves across the view under 0.5 m/s
  along the camera's side axis (0x82855ED8; squared under 0.25,
  0x820DABDC) as she aims in, else 0; 0 without a body, and 0 the frames
  she stays aimed in.
- The aim assist's sticky yaw (0x824C5098, 0x824BAB40) is
  `m2_engine::aim_assist` (#1066).
- Ported: #926, the yaw pull's test #1310.
- The camera's one-frame flag +0x98C (cleared at the end of 0x824C5520)
  is fire held. Message 0x7DC67A95 sets it (0x824C5E18); the on-foot
  input 0x824333E0 sends it every frame bit 0x00100000 is set on the
  pad's held mask (+0x20) and its allowed mask (+0xC). `PadInput_Update`
  0x8225D188 sets bit n while byte n of the pad's 25 is over 0x80;
  0x8285A0E8 fills them from XInput: 1 to 4 the d-pad, 5 to 8 Y, A, X,
  B, 9 to 16 the two sticks' halves (9 and 10 the left across), 17 the
  left trigger, 18 the left bumper, 19 the left stick's press, 20 the
  right trigger, 21 the right bumper, 22 the right stick's press, 23
  Start, 24 Back (the triggers as `(t - 30) x 255 / 225` from 31 up).
  The flag zeroes the yaw pull for the rest of the lock (0x824C4B70) and
  picks the aim assist's flagged stick strength (0.8) when the stick is
  not full over (0x824C5098). Ported: `Player::auto_look`,
  `m2_engine::aim_assist`.
- The left trigger held (bit 0x00020000) sends 0xDF09BB24 (aimed in,
  +0x7CD = 1), else 0x77ED14F8 (+0x7CD = 0).
- The camera's +0x984 is the left stick's across (message 0x48CE9E56,
  sent every frame by 0x824333E0 with axes 9 and 10). 0x824C5200 passes
  it to 0x824C5098 in f5, which overwrites f5 before any use
  (0x824C50BC): it has no effect.

## The car camera's target

The car (and boat) camera, class 0x820F01F0, sits behind its target by
its distance (0x824C0518, 0x824C06F0). The target (0x824C03F0) is the
vehicle's origin raised straight up by its offset's height (absolute
value, +0x678). The offset's level part (+0x674, +0x67C) is turned by
the vehicle's heading alone (0x82855048). So the target stays above the
car however it rolls or pitches. The target height (+0x648) rises at once
and comes down keeping 0.8 of the gap each sixtieth (0x820B8034, through
0x824BB050). Ported: `m2_engine::pad_camera::car_target`. Before that,
the port turned a model-space point with the car, so a flipped car's
camera aimed into and under its body. The 2 m height is still the port's
own; the 360's comes from the seat's preset link (0x8243EAC0) and is not
read yet.

## Looking while steering: tanks and helicopters

- **Tank** (class 0x820F0338, update 0x824C86E0, handler 0x824C8AD0). The
  right stick turns the view on both axes, whatever the left stick does. The
  view lines up behind the hull only on message 0x35924710, which
  `TankInputCtl_PostPadInput` (0x82430CD8) posts with the A/X axis alone
  ([player-slot.md](player-slot.md)); the left stick drives too and is not in
  it. While A or X is held the handler also drops the eased look inputs every
  frame, so the stick then turns the view slowly, and letting it go lines the
  view up again.
  Its place goes by the pitch: the point it turns about is `FocusOffset` on
  the hull, raised by `FocusOffsetYAtMaxPitch`, and its distance is scaled
  toward `CameraOffsetScaleAtMinPitch` and `...AtMaxPitch` (`TankRig`;
  [gaps/tank-camera-rig.md](gaps/tank-camera-rig.md)).
- **Helicopter** (class 0x820F0240, update 0x824C1EB0, handler 0x824C2480).
  The camera takes the right stick's up and down only. Its across goes to the
  helicopter's turn (0x824307C0), and the camera's yaw trails the heading by
  `YawLag`. There is no look to the side apart from the helicopter's.
- Ported: `m2_engine::pad_camera` (`TankLook`, `TankView`, `HeliLook`,
  `HeliFollow`) and `crates/m2-alpha/src/drive_controls.rs`. What was wrong,
  and what is invented for the keys and the mouse:
  [gaps/look-while-steering.md](gaps/look-while-steering.md).

## Clearance

0x824BDE40 keeps the camera clear of what lies between it and her: nine
rays from 1.5 m over her feet to the eye and to the frustum's corners 1 m
in front of it, and from those corners to the eye (0x824BCDE8). The
camera is pulled toward that point by the blocked length, eased by
sixtieths (0.875 kept pulling in, 0.95 letting out), never closer than
0.2 m outside the one followed: nine more rays run in along the camera's
line at their shape alone (0x82184C10) and the furthest out any of them
strikes, plus 0.2 m, is the least clear length. It also sets the camera's
near plane (+0x5D0, to the view's block by 0x824BE628): half the square of
the clear length past that, from 0.2 m up to 1 m less the pull. Ported:
`crates/m2-engine/src/camera_clear.rs`, which lists what is not (the hold
on an obstacle struck before).

Every camera class shares it (the base class's virtual, in all twelve
camera vtables 0x820EC824..0x820F03CC). For a vehicle the point it sweeps
from is 1.5 m over the rider it follows or, when it follows the vehicle,
where the camera's line first
enters the vehicle's box (0x824BDB00: a point 1.5 x the camera's distance
to the centre of mass along its forward axis, walked toward the centre in
tenths). Ported: `camera_clear::body_point`, `Player::keep_chase_clear`
(the vehicle and its turret and gun skipped, 0x824BC938).

Which is followed (0x824BDD50): a vehicle body (kind 2) whose drive
(+0x158) is null or counts fewer than three wheels (+0x208) follows its
first human rider whose +0x30 is true; any other follows itself. Only the
car class writes +0x158 (0x821897F8: a 0x284-byte car action, vtable
0x820C9438, built when the car is awake), and its set-up 0x8219B5A0 sets
+0x208 to the number of `_CarWheel` nodes (store 0x83651D2C). On the human
body (vtable 0x820C7E48) +0x30 is 0x8217DC30, its byte +0x40, set through
+0x2C (0x8217DC38) by 0x82185408 on events 3, 0xB and 7 when one of the
object's rider links (0x836540FC) is to a player's character
(0x824675F0, the player pool 0x83657FA8). So a car's body is followed and
in a tank, boat or helicopter she is. Ported: `camera_clear::follows_rider`.

**Known issue, low severity (#1550), left open by the owner's decision of
2026-12-18:** the easing above is kept. A view swung quickly under a floor,
such as a tank camera looking up, therefore shows from below it until the
pull catches up: about 0.33 s in the tests. Pinned by
`a_tank_camera_dips_under_a_thin_floor_while_it_eases_in` and
`a_tank_camera_dips_and_comes_back_on_a_slope`
(`crates/m2-alpha/src/player.rs`). The unported hold (+0x4D0..+0x4DC) keeps
an obstacle already struck, so by that description it would not act before
the first strike (inferred: its code is not read in detail here).

Also open: when the clearance follows her and she is drawn in her seat, the
port sweeps from 1.5 m over the vehicle's origin, not over her seat, because
`Player::chase` sets her position to the origin just before
`Player::keep_chase_clear`. Otherwise (a car, or a driver hidden under a
hatch) it sweeps from the point on the vehicle's box.

## Binoculars and scope

The binocular camera (class 0x820EC8D8) is in
`crates/m2-engine/src/binocular_camera.rs` with its provenance: look,
limits, zoom, lens, eye. A gun's scope is the same camera with the scope's
`WeaponScope` record (`MinZoomLevel`, `MaxZoomLevel`, `ZoomMultiplier`,
`StartingZoom`, `bContinuous`; reader 0x823EF900, passed at 0x824366CC).

- **Depth of field** (0x824BF700): from the distance `d` to where the
  player slot's view ray last hit (+0x114, 0x8243B250; 200 m, read the next
  frame), sharp from `d`/2, soft from 1.5 `d` to 3.5 `d`, by
  `0.6 + 0.4 x` the zoom's share of its range. It is the view's own focus
  while the camera is up; a script's `SetFocusParams` still wins.
- **A shot's kick** (0x824BE280, message 0xD2E200D7 from the gun's fire
  0x82283A10): `(r - 0.5) x 0.3 x 0.025` rad of yaw and 0.00375 rad up,
  added outright on the next update.
- **Aim offsets** (0x82442D00, scope only): her `RTHuman` +0x28/+0x2C turn
  the drawn view only, within its limits. Their writer is not found: of
  the 70 functions that refer to the store (0x83657304, records of 0x48
  bytes, 0x823C5E58), none stores to +0x24..+0x2C of the record or forms
  a pointer to them other than the readers (2026-12-14). The gun's
  update (0x8227F958) turns its aim by them the same way.
- **Raising the scope**: the right stick's press (pad action 22, bit
  0x00400000 of the pressed mask) in the on-foot input (0x824333E0) calls
  0x8243AC38 with the primary gun's scope record (store 0x83652890), or
  with the binoculars' defaults when it has none. The layer it adds
  (vtable 0x820ECBA8, flagged a sniper's) sets her record's +0x3C bit 2
  (scoped, 0x824429F8); the gun's update turns its aim by the offsets
  only while that bit is clear. The same press in the layer's input
  (0x82442D00) ends it, and so does her reload starting (message
  0xE8B72721 from `Weapon_StartReload` 0x822857B0, read in
  `Binoculars_Update` 0x824432E0). Ported: `game::scope_next`.
