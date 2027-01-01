# Turret turning, vehicle lamps, the save dialog and hibernation helpers

This page covers the uncited functions of 0x82270000-0x82280000 of the
Xbox 360 program:

- how a **turret** turns: the way round it picks so the barrel does not
  sweep through a wall, when it counts as aimed, and the coupled turrets
  that follow it;
- the **vehicle lamps** system (`PgSysVehicle`): which lamps light from
  the driver's inputs;
- the **Xbox save dialog** and the storage device code under it;
- small **hibernation** helpers: the record pool and the position check;
- a 200 m object grid, named only.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `turretlights-2026-12-02`). Turret controllers are set up
by `Turret_Create` (see [usables.md](usables.md)).

## Summary

- Traced: a turret does not swing its barrel through things
  (`Turret_PickTurnWay` 0x82275198). When the yaw it wants is more than
  **15°** from where it points, it tests both ways round. Each test
  (`Turret_SweepClear` 0x82274E10) casts rays from the pivot along the
  arc in steps of at most **45°**, out to the barrel's length less 0.1 m.
  It does the same for the back of the turret (the arc turned by 180°),
  out to 0.55 x the size of the turret's box. The shorter way is tried
  first. A ray that hits something blocks that way,
  unless the body it hits carries material 0x2003. When both ways are
  blocked it sets flag 0x4 (+0x74) and still turns to the yaw wanted.
- Traced (2026-12-16): the yaw wanted (+0xC) is itself moved toward the
  aim point at `MaxYawSpeed` (0x82274530, the point seen in the hull's
  frame), and the turret's body is driven after it. The sweep compares
  that with where the body points, so it is made only when the body is
  held back by more than 15°, and its arcs lie level with the hull.
- Traced: `TurretCoupling` ties a turret to one it follows. `Type` 0: after
  its own step a turret gives its slave its aim point and steps it, by the
  slave's own limits (`Turret_Step` 0x82275608); a tank's cupola gun is a
  turret that only tilts, coupled to its ring. Any other type copies the
  angles.
- Traced: the back's reach is measured once, the diagonal of the
  turret body's box x **0.55** (+0x4C). The barrel's length
  (`Turret_BarrelLength` 0x82274858, +0x48) is VMX code when not set.
- Traced: a turret counts as **aimed** (`Turret_IsAligned` 0x82273A98)
  when its yaw bone and pitch bone (hashes at +0x50 and +0x54;
  0x6C915363 means none) both point within **cos 0.985 (about 10°)** of
  the target. The looser test, **cos 0.866 (30°)**, is used when the
  caller asks for it (`Turret_BoneAligned` 0x822739D8).
- Traced: a turret's angles, and its locked flag (0x80), are copied to the
  turrets coupled after it (`Turret_CopyToCoupled` 0x82275AA0, the chain
  at +0x58). When its angles change by more than 1e-4 it sets 0.5 on the
  owner's component 0x83657D44 (+0x64) (`Turret_UpdateAim` 0x82275B40).
  Inferred: a turning sound's timer.
- Traced: **vehicle lamps** (`VehLights_FromInputs` 0x82277020) are
  driven from the control queue 0x831B81D0. The inputs it reads are
  throttle 0x7D3B632C, brake 0x0490757F, handbrake 0x37086E0A and
  0x55B8E0A1.
  - For a car, lamp kind **2** lights while the vehicle's virtual +0x13C
    holds and the brake input (X) is above 0. Inferred: reversing lamps,
    in reverse gear.
  - Lamp kind **1** lights while the vehicle's virtual +0x140 (Inferred:
    the brake force) or its handbrake value is above 0, unless kind 2 is
    lit. Inferred: brake lamps.
  - A vehicle with no driver lights neither.
- Traced: the save dialog allows at most **50** saves on a device
  (`SaveDlg_CheckSaveCount` 0x82270D38). It asks the player to free
  blocks when the device has too few (`SaveDlg_CheckFreeSpace`
  0x82270A98; text `ifs.loadsave_xbox.save02`, `freemoreblocks`).
- Traced: hibernation keeps a pool of **4,000** records (`Hib_AllocRecords`
  0x82278B58).
- Traced: a position given to hibernation is pulled inside the world's
  box less **10 m**, with its height held to **±990 m**
  (`Hib_SanitizeXform` 0x8227A028). A rotation whose length is more than
  0.1 off 1 is reset to none.
- The port (2026-12-09): her vehicle's main turret picks its way round
  as `Turret_PickTurnWay` does (`m2_engine::turret_way`), the arcs
  tested against the world's fixed bodies with her gun's present pitch
  for both ends (inferred). Until 2026-12-16 the sweep was made for the
  whole turn to the camera, level with the world, and a blocked turret
  stayed: on a slope it did not turn at all (#1526);
  material 0x2003 is not kept, so nothing is let through. Before that
  turrets turned straight to their aim with no sweep test. Its
  lamps (2026-12-23, `m2_engine::vehicle_lamps`) light the reversing
  lamps in reverse gear with the throttle held back (X), and the brake
  lamps from the brake or handbrake while the reversing lamps are off. AI
  drivers' controls go through the same rule (inferred). A tank has no
  gearbox here, so its reversing lamps light while X is held and not
  braking it (inferred). Boats and helicopters light neither. Before that
  the reversing lamps lit while rolling backwards faster than 0.3 m/s.

## Turrets (recovered code)

A turret controller (store 0x83656A90, 120 bytes) holds its two angles
(+0xC yaw, +0x10 pitch), its bone hashes, the next coupled turret (+0x58),
its owner (+0x6C) and flags (+0x74: 0x80 locked, 0x20 chain flag, 0x8
motor on, 0x4 blocked).

- `Turret_SetLocked` 0x82273B70 sets the locked flag and passes it down
  the chain (`Turret_SetChainFlag` 0x82273BE8). When locked it turns on
  the motor of the turret that drives each bone (`Turret_MotorOnForBone`
  0x822742D0, `Turret_SetMotor` 0x82274420).
- How fast a turret turns and tilts each frame: [vehicle-weapons.md](vehicle-weapons.md).
- `Turret_DriveBones` 0x82272688 turns the yaw and pitch bones by the
  angles about each bone's axis (VMX code, partly undecompiled).
- `Turret_ReleaseConstraints` 0x822737C8 and
  `Turret_ReleasePitchConstraint` 0x822738F8 drop the turret's
  constraints from the owner's body.
- `Angle_NearestWrap` 0x82274488 brings an angle within π of another.

## Vehicle lamps (recovered code)

`VehLights_Subscribe` 0x822763D8 joins the control queue 0x831B81D0, the
object event queue 0x831C2498 and queue 0x83232DB0 as `PgSysVehicle`.

Each frame, `VehLights_Update` 0x82276508 does four things:

1. It reads object events (`VehLights_OnObjectGone` 0x82276CC8).
2. It reads damage changes (`VehLights_ReadDamage` 0x822774A8). These set
   the lamp state bits, and a broken lamp stays dark. Which part breaks which
   lamp: [gaps/torn-doors-broken-lamps-and-bars.md](gaps/torn-doors-broken-lamps-and-bars.md).
3. It reads the control inputs (`VehLights_ReadControls` 0x82276E58).
   These are grouped by vehicle and handed to `VehLights_FromInputs`.
4. It switches lamps on or off by kind (`VehLights_SetKind` 0x82276610,
   lamp list 0x83657078, state 0x83657044).

The rule for vehicles of physics kind 3 uses the throttle at +0x28 of the
drive (dead zone 0.1) and the forward speed. Open: what it means exactly.

The scripts switch parts by the same kinds (`Vehicle.SetParts`, 0x82276828).
Kind 4, `CtrlRotation`, is no lamp: it switches a bone that turns on its own.
Inferred: that an alarm tower's light turns so; its script asks for it, but no
tower's records have been seen
([gaps/alarm-tower-lights.md](gaps/alarm-tower-lights.md)).

`VehLights_UpdateHead` 0x82276A90 switches a vehicle's kind 5 lamps
(list 0x78CF19B9) on when a value (+0x160 or +0x158) is at most 5. Open:
what that value is (the game has no day and night).

## Save dialog and storage (recovered code)

`SaveDlg_Update` 0x82270210 and `SaveDlg_Step` 0x8226F890 (see
[road-routes.md](road-routes.md)) step the dialog through about thirty
states. They show `ifs.loadsave_xbox.saveNN` texts and run the storage
calls one at a time: `Storage_PickDevice` 0x8227D378, `Storage_OpenContent`
0x8227D9C0, `Storage_WriteBegin`/`Poll` 0x8227DAB0/0x8227DB38,
`Storage_ReadBegin`/`Poll` 0x8227DBB0/0x8227DC38 and
`Storage_DeleteContent` 0x8227DEA8. `Storage_FreeBlocks` 0x8227D198
gives the free space in blocks. The save records themselves are on
[save-slots.md](save-slots.md).

## The port today

| What | 360 | Rust |
|---|---|---|
| Turret turning | the clear way round, 45° ray steps, blocked flag | straight to the aim |
| Turret aimed | both bones within about 10° (30° loose) | not checked |
| Brake lamps | brake force or handbrake above 0, not while reversing | brake or handbrake, not while reversing |
| Reversing lamps | reverse gear and X held | reverse gear and X held; a tank: X held and not braking (Inferred) |
| Saves per device | 50 | PC save folder, no limit |

## Port checklist

1. Turn a turret the way round that is clear: test both arcs with rays in
   steps of at most 45°, out to the barrel's length less 0.1 m in front
   and 0.55 x the turret box's diagonal behind. Do not turn when both
   are blocked, and skip the test under 15°.
2. Light the reversing lamps from reverse gear with X held. Light the
   brake lamps from brake or handbrake force, but not while reversing.
3. Count a turret as aimed when its yaw and pitch bones are within about
   10° of the target.

## Measurement

Coverage: 124 functions cited (112 named now, tag
`turretlights-2026-12-02`, and 12 hibernation and store helpers already
named), all new to the count: 6,897 to 7,021 of 38,832 functions (17.76%
to 18.08%).

For the port: put a tank's turret against a wall and aim behind it. Log
whether it turns the long way round (360: yes; port today: it turns
through the wall).

## Still open

- What lamp kind 5's switch value is, and the lamp rule for physics
  kind 3.
- What material 0x2003 is (rays that hit it do not block a turret).
- The 200 m object grid (0x822717F8 on): what it holds and its two flags.
