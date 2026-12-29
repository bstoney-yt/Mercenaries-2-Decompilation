# The camera during a hijack: far off, and on the wrong side of her

Functional bug · P1 · changed, **not yet play checked**. From the play test
of 2026-12-24 (a PMC Scorpion90, an M113 Armadillo, the armoured truck of
OilCon002). Refs #1742; #1544 is an earlier report of the same thing. Neither
the 360 program nor the game's data was at hand: the addresses come from the
notes linked here.

## What the original does

| Stage | What is known | Level |
|---|---|---|
| Before | On foot: her chase camera ([camera.md](../camera.md)) | Recovered code |
| From the start to her in the seat | **Unknown**, see below | |
| In the seat | The seat's camera, from the vehicle's records (0x824440B0, 0x8243EAC0) | Recovered code |
| Failed | On foot again, or the limp camera while she lies | Recovered code |

- camera.md says the hijack's camera is the seat's from the start, as "a
  hijack is an entering". What was read is that the seat-**entering** message
  (kind 2) makes the human mode (0x82443AC8) switch to the enter-seat mode
  (0x82443D00). That a hijack posts that message is **Inferred**: the notes on
  its start (0x822A3098, [riders.md](../riders.md)) name a script event, the
  riders' records and, for a player, an object of kind 0x31DB4F50 and 0x6B0
  bytes, and no such message.
- The game's data speaks against it. `MrxActionHijack` places no camera, but
  sets the focus `SetFocusParams(0, 0, 0.1, 4, 6, 1)`: soft from 4 m off, wholly
  blurred past 6 m (**recovered data**). A tank seat's camera is about 10 m
  off, so she would be a blur throughout.
- The footage used before 2026-12-01 had her and the crewman filling the
  picture, some 2 to 3 m off (**Approximated**, from the text commit 3c12025a
  took out; the footage was not looked at again).

So the original's camera is near her, and from which side is **Unknown**.

## Ours, before

1. The seat's rig, placed but not run: no drift behind a car, no lag, no
   turret camera's limits. A wheeled vehicle's view kept whatever way she
   last looked on foot.
2. No clearance ([camera.md](../camera.md), "Clearance", which every camera
   has): other vehicles and walls stood between. The pull was the one left
   from the last vehicle she drove.
3. It looked at the vehicle, not at her: 9.50 m back and 0.40 m up on the
   M113. With her ahead of the hull, the hull hid her
   (`the_seats_own_camera_does_not_see_her_ahead_of_a_tank`, on a made-up tank).

"Her feet 3.23 m over the hull" was a fault of that log line, mended in
[people-placed-round-vehicles.md](people-placed-round-vehicles.md).

## Ours, now (`crates/m2-alpha/src/hijack_camera.rs`)

- **From the code:** the seat's camera is run each tick as when she drives
  (`Player::chase`), and gives the way it looks.
- **From the data:** it stands at most 4 m from her, where the focus begins to
  go. That the camera stands there is **Invented**.
- **Invented:**
  - It looks at her chest, eased.
  - When the vehicle or something round it hides her for 0.3 s it cuts to the
    nearest way round that shows her, trying every 30 degrees and three
    pitches, at most once a second. Between cuts it holds: the camera before
    2026-12-01 swung with her clips and looked wrong in play.
  - Hidden by the scripts (in through the hatch), it stays as it is.
  - The clearance runs from her chest on any vehicle; the 360's starts from a
    car's own body.
- As the hijack completes, the seat's camera starts from its own place.

## Still different or unknown

- Which camera the 360 uses. To read: who posts kind 2 to 0x82443AC8, what the
  0x31DB4F50 object is, and what follows vehicle flag 0x40000000.
- The scripts' focus and field of view are not drawn in a hijack: its scripts
  run in a host of their own, whose view settings nothing reads. The values
  each section gives the field of view are not in the notes.
- The change of camera is a cut; the 360 blends its camera layers
  (0x824B75C8).
- PmcCon004's hijack of Solano's Mi35 plays in the contract's scripts
  (`ridehijack.rs`): its buttons are shown
  ([mi35-hijack-prompts.md](mi35-hijack-prompts.md)), its clips are not, and
  it has no camera of its own.
- The M113's 0.40 m: its `CameraTank` height is taken from the turret ring, or
  from the vehicle's origin without one. Which the 360 does then is not known.
  It is the driving camera too, and is left alone.
- camera.md gave the car or tank preset's table as 0x83652EF0. In
  [components.md](../components.md) that is `CameraHelicopter`; the car's link
  is 0x83652E74, its preset 0x83652E28 and `CameraTank` 0x83652FE8.
- Where the people themselves are placed is not changed here.

## Verification

On made-up vehicles, without the game's clips, so her places are made up too:
`a_tanks_hijack_is_seen_through_its_stages`,
`a_trucks_hijack_is_seen_through_its_stages`,
`the_seats_own_camera_does_not_see_her_ahead_of_a_tank`,
`the_seats_way_is_held_while_she_is_seen`,
`what_stands_round_the_vehicle_does_not_come_between` (`hijack_camera.rs`),
`the_hijacks_camera_ends_with_it` (`hijack.rs`).

**Play check:** hijack a Scorpion90, an M113 and the armoured truck in
OilCon002 to the end, one of them with other vehicles close by, and fail one
on purpose. She should stay in view, near, without swings; then the usual
driving camera, or the one on foot. Keep every `hijack camera:` line (each
stage as it starts and a second later, and each cut: the camera, her chest,
both on the vehicle, and where the seat's own camera would be), and the
`hijack:` lines round them. Footage of the same three on a 360 would settle
the side and the distance. `--hijack-camera-log` writes the camera of every
frame, to lay beside a recorded run of the original
([hijack-camera-log.md](hijack-camera-log.md)).
