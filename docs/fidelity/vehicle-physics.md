# Vehicle physics actors and car handling

This page maps the physics side of every moving thing in the 360 program:
the physics-actor classes (car, tank, helicopter, jet, boat, prop, debris,
building, ragdoll, winch, terrain), the interface they share, the Havok
actions and listeners that step them, and the car's handling record. The
drive, suspension, tyre, helicopter and boat steps themselves are already
ported and cited in `physics.rs` and `tuning.rs`; see also
[flight.md](flight.md) for helicopters and boats.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `vehphys-2026-12-02`).

## Summary

- **One actor per physics object.** Every object with physics owns an
  actor whose vtable says what it is. The kind number (vtable +0xE0)
  matches the port's `box_clear` list. There are 13 concrete classes on
  one abstract base (0x820C8118). They differ mostly in their build
  (+0x120), their per-step work (+0xD0) and their controls (+0x134).
  (Traced)
- **Cars driven by the AI get fixed handling.** After every physics step
  (0x82153238), a car with a driver checks whether a player is driving
  it. If one is, it uses its own `_CarPhysicsV2` record. If the driver is
  not a player, it swaps in a copy of the record with 38 fields replaced
  by constants. The copy step applies only the steering, speed, brake and
  grip fields, so AI-driven cars brake, grip and steer the same whatever
  the model. The port does not do this. (Traced)
- **Damage does not change handling.** Nothing outside the vehicle
  physics block calls into the car simulation. Its handling record is
  set only by the build and by the driver swap. (Traced, at the call-graph
  level; vector code inside the steps is not decoded.)
- **Upside-down cars post events.** A car lying upside down and almost
  still posts event 5 to the queue at 0x8322DA60, and event 6 once it is
  upright again. (Traced)
- **Car-on-car hits post a physics event.** The car's contact listener
  posts event 0x39D42118 for the other car when a car hits it fast
  enough. The struck car's own handler (vtable +0xEC,
  `CarPhys_OnPhysicsEvent` 0x82189F38) remembers which half was hit and
  restarts a timer that the drive step reads (round 68, below). (Traced;
  the name of the hash is Open.)

## The physics-actor classes

Every class below inherits the base slots listed in the next section.
"Build" is vtable +0x120, run when the object's physics is made or rebuilt
(0x821831B0).

| Kind | Class | Vtable | Deleting dtor | Build (+0x120) | Controls (+0x134) | Notes |
|---|---|---|---|---|---|---|
| 0 | `_PropPhysics` | 0x820C8CE8 | `PropPhys_DeletingDtor` 0x8218EBA8 | 0x8218EBF8 | none | Own +0x9C (0x8218EE78), +0xA0 (0x8218EEF8), +0x130 (0x8218EFC8) |
| 2 | Car (`_CarPhysicsV2`, bikes too) | 0x820C8560 | `CarPhys_DeletingDtor` 0x82188C68 | 0x82189448 | 0x82189A68 | The most overrides; see "Cars" below |
| 3 | Tank (`_TankPhysics`) | 0x820C9040 | `TankPhys_DeletingDtor` 0x82194198 | 0x82194520 | 0x82194298 | +0x124 0x82194430 |
| 4 | Helicopter | 0x820C87E0 | `HeliPhys_DeletingDtor` 0x8218BB78 | 0x8218BCB8 | 0x8218C018 | Own +0x2C, +0xC4, +0xC8, +0x124 (0x8218BF90, 0x8218C508, 0x8218C370, 0x8218BE78) |
| 6 | `_BuildingPhysics` | 0x820C8428 | `BuildingPhys_DeletingDtor` 0x82188830 | 0x82188890 | none | Nearly all base slots |
| 7 | `EffectAiOccluder` stand-in box | 0x820C8BB0 | `OccluderPhys_DeletingDtor` 0x8218DE30 | 0x8218E3A0 | none | Own +0x88, +0x8C, +0x114 (0x8218E0D8, 0x8218E218, 0x8218E5C0) |
| 8 | Jet | 0x820C8940 | `JetPhys_DeletingDtor` 0x8218CA20 | 0x8218CAA8 | none | +0x04 0x8218CCB0 runs four parts: 0x8218CDD0, 0x8218CFC8, 0x8218D4B8, 0x8218D7E8 |
| 9 | Winch | 0x820C92B0 | `WinchPhys_DeletingDtor` 0x82195528 | 0x821827F8 | 0x82198118 | +0x04 is the winch update 0x82195780; +0xC8 0x821986C0 |
| 10 | Boat (`_BoatPhysics`) | 0x820C82C0 | `BoatPhys_DeletingDtor` 0x82187F58 | 0x82188000 | 0x82188280 | +0x124 adds the boat action (0x82188158); +0x64 0x821884B8 |
| 12 | Ragdoll | 0x820C8EC0 | `RagdollPhys_DeletingDtor` 0x8218F400 | 0x8218F980 | none | Own +0xF8, +0xFC (0x82191010, 0x82191090) |
| 13 | `PhysicsActorTerrainMesh` | 0x820C9178 | `TerrainPhys_DeletingDtor` 0x82194810 | 0x821948C0 | none | Terrain cells |
| 14 | `_DebrisPhysics` | 0x820C86A8 | `DebrisPhys_DeletingDtor` 0x8218B6D8 | 0x8218B728 | none | +0x104 0x8218B818 |
| 15 | Not identified | 0x820C8A78 | `Kind15Phys_DeletingDtor` 0x8218DD40 | base | none | |

The abstract base (0x820C8118, `PhysActor_DeletingDtor` 0x82180AA8) leaves
+0xE0 and +0x12C pure. Its constructor is `PhysActor_Construct`
(0x821808D8), and every class's teardown ends in `PhysActor_Destruct`
(0x82180AF8). People (kind 1) and kind 5 use other vtables, outside this
block.

## The shared interface

The actor keeps its bodies in a list at +0x4C (count +0x50); the first is
the main body (`PhysActor_GetMainBody`, +0xF4). These base slots are
established; the rest are listed in the Open section.

| Slot | Function | What it does |
|---|---|---|
| +0x08 | `PhysActor_ApplyImpulseToBody` 0x821816F8 | Impulse on body *i*, scaled by the physics time scale at 0x83133EF0 |
| +0x10 | `PhysActor_ApplyImpulse` 0x82181818 | Linear impulse on the first body |
| +0x14 | `PhysActor_ApplyImpulseAtPoint` 0x82181858 | The same at a point |
| +0x1C, +0x20 | `PhysActor_OnRagdollStart` 0x821818D8, `PhysActor_OnRagdollStop` 0x821819E8 | Called by a rider's ragdoll start and stop (0x82427828, 0x824279F8) |
| +0x24, +0x28 | `PhysActor_ActivateBodies` 0x82181AB0, `PhysActor_DeactivateBodies` 0x82181B30 | 0x8261F048 / 0x8261F0B0 on every body in the world |
| +0x34, +0x38 | `PhysActor_ForwardSpeed` 0x82182100, `PhysActor_SideSpeed` 0x82182188 | Velocity along the forward and side axes |
| +0x3C, +0x40 | `PhysActor_GetPosition` 0x82181BB0, `PhysActor_GetRotation` 0x82181C00 | The first body's transform |
| +0x4C, +0x50 | `PhysActor_GetLinearVelocity` 0x82181C58, `PhysActor_GetAngularVelocity` 0x82181CE8 | The first body's, or zero with no bodies |
| +0x54, +0x58, +0x5C | `PhysActor_GetForwardAxis` 0x82182210, `PhysActor_GetSideAxis` 0x821822B8, `PhysActor_GetUpAxis` 0x82182370 | Local Z, minus local X and local Y from the rotation |
| +0x60 | `PhysActor_GetMass` 0x82182418 | The bodies' masses summed |
| +0x78 | `PhysActor_GroundGap` 0x82185AB0 | Height of the box centre over the ground query 0x82194E20 (Inferred) |
| +0x84 | `PhysActor_SetTransform` 0x82181D78 | Moves every body with the object (Inferred) |
| +0xC8 | `PhysActor_VtC8_Reset` 0x82181110 | Sets +0x90 back to its unset value; if not attached under a parent, syncs the entity (+0x114) |
| +0xD0 | `PhysActor_PostStep` 0x82181170 | Run for every actor after each physics step by 0x82153238 (vector code) |
| +0xE0 | kind | A constant per class (table above) |
| +0xE4 | `PhysActor_HandleMessage` 0x82185558 | Constraint and attachment messages (Inferred) |
| +0xF8 | `PhysActor_PairConstraintsOnce` 0x82184290 | Once every body is in the world, pairs the entity's constraints (0x82160FF8) |
| +0x108 | `PhysActor_ClearKeyframe` 0x82186150 | Clears keyframed motion; the car overrides it (0x8218AFB8) |
| +0x110 | `PhysActor_MoveEntity` 0x82184CC8 | Writes a transform to the owning entity (0x823F8178) |
| +0x114 | `PhysActor_SyncEntityFromBody` 0x82181620 | Entity transform from the main body, moved only when it changed |
| +0x128 | `PhysActor_BuildBodies` 0x82182848 | The shared body builder |

`PhysActor_BuildDefault` (0x821827F8) is the winch's build and is also
called by the car, prop, debris, helicopter and jet builds.

## Havok actions and listeners

Each class steps through Havok actions (vtable slot 3 is the step) and
hears contacts through listeners. All share `PhysAction_Construct`
(0x821805A0) and `PhysAction_Destruct` (0x82180660).

| Vtable | Deleting dtor | Step or callback | What |
|---|---|---|---|
| 0x820C8400 | 0x82187DC8 | 0x821999E0 | Boat action (float 0x82199548 is its slot 9) |
| 0x820C8918 | 0x8218BA30 | 0x821A38F0 | Helicopter action |
| 0x820C9408 | 0x8219B470 | `CarContact_PointAdded` 0x8219B038 | Car contact listener |
| 0x820C9438 | 0x8219B4C0 | 0x8219EBF0 | Car action; slot 9 `CarAction_UpdateWheels` 0x8219E9E0 |
| 0x820C9460 | 0x821A0B90 | 0x821A0C00 | Sweep action (see GAPS.md) |
| 0x820C9488 | 0x821A1078 | 0x821A0E90 | Action stepped on every third call |
| 0x820C94D8 | 0x821A3BD8 | `TimerAction_Step` 0x821A3C48 | Counts +0x28 down by the step time |
| 0x820C9548 | 0x821A46A8 | 0x821A49E8 | Tank action |
| 0x820C9574 | made by `TankContact_Construct` 0x821A3D88 | `TankContact_PointAdded` 0x821A3F00 | Tank contact listener |
| 0x820C9594 | 0x821A6448 | 0x821A65D0 | Turret action |
| 0x820C95BC | 0x821A6808 | 0x821A7608 | Water action (sinking) |

## Cars

### The `_CarPhysicsV2` record

The record is 0x18C bytes. The offsets come from the schema reader
`Comp_ReadSlow__CarPhysicsV2` (0x823EB210), which fills the record in
field order. (Traced)

| Offset | Field | Offset | Field | Offset | Field |
|---|---|---|---|---|---|
| +0x000 | `Mass` | +0x084 | `RearWheelSuspExpLength` | +0x108 | `GravityFactor` |
| +0x004 | `SteerMaxAngle` | +0x088 | `RearWheelSuspCmpLength` | +0x10C | `ExtraInvisibleSpringLength` |
| +0x008 | `SteerMaxVisualAngle` | +0x08C | `RearWheelFrictionFwd` | +0x110 | `SuspSteerSwayAmp` |
| +0x00C | `SteerSpeed` | +0x090 | `RearWheelFrictionSide` | +0x114 | `InertiaTensorX` |
| +0x010 | `SteeringInertia` | +0x094 | `RearEmergencyBrake` | +0x118 | `InertiaTensorY` |
| +0x014 | `SteerNoInputInertia` | +0x098 | `RearBrake` | +0x11C | `InertiaTensorZ` |
| +0x018 | `SteerDiffSignInertia` | +0x09C | `RearRev180FrictionMulti` | +0x120 | `CenterOfMassOffset` (x, y, z) |
| +0x01C | `LowSpeedSteerSpeed` | +0x0A0 | `GearRatioPrimary` | +0x12C | `LowSpeedSteerBoost` |
| +0x020 | `LowSpeedLimit` | +0x0A4 | `GearRatioReverse` | +0x130 | `BikeRollAngVelForMaxRoll` |
| +0x024 | `HighSpeedSteerLoss` | +0x0A8 | `GearRatio1` | +0x134 | `BikeRollAngleAtLoSpeed` |
| +0x028 | `HighSpeedSteerLossBrakeMulti` | +0x0AC | `GearRatio2` | +0x138 | `BikeRollAngleAtHiSpeed` |
| +0x02C | `HighSpeedSteerLossNoThrottleMulti` | +0x0B0 | `GearRatio3` | +0x13C | `BikeRollAngleFromInput` |
| +0x030 | `LinearDampening` | +0x0B4 | `GearRatio4` | +0x140 | `BikeRollStabilityStrength` |
| +0x034 | `AngDampeningX` | +0x0B8 | `GearRatio5` | +0x144 | `BikeWheeliePitch` |
| +0x038 | `AngDampeningY` | +0x0BC | `GearTorqueMultiReverse` | +0x148 | `BikeWheeliePitchStrengthUp` |
| +0x03C | `AngDampeningZ` | +0x0C0 | `GearTorqueMulti1` | +0x14C | `BikeWheeliePitchStrengthDown` |
| +0x040 | `MaxSpeed` | +0x0C4 | `GearTorqueMulti2` | +0x150 | `BikeWheeliePitchHiSpeedRatio` |
| +0x044 | `EngineTorque` | +0x0C8 | `GearTorqueMulti3` | +0x154 | `BikeWheelieSteerAbility` |
| +0x048 | `HiSpeedGrip` | +0x0CC | `GearTorqueMulti4` | +0x158 | `BikeWheelieSideDamp` |
| +0x04C | `ReverseMaxSpeed` | +0x0D0 | `GearTorqueMulti5` | +0x15C | `BikeExtraDampRoll` |
| +0x050 | `FrontWheelRadius` | +0x0D4 | `GearMaxRPM` | +0x160 | `BikeExtraDampPitch` |
| +0x054 | `FrontWheelSuspStrength` | +0x0D8 | `GearMinRPM` | +0x164 | `BikeExtraDampYaw` |
| +0x058 | `FrontWheelSuspDamp` | +0x0DC | `GearOptRPM` | +0x168 | `BikeAirControlYaw` |
| +0x05C | `FrontWheelSuspExpLength` | +0x0E0 | `GearUpshiftRPM` | +0x16C | `BikeAirControlPitch` |
| +0x060 | `FrontWheelSuspCmpLength` | +0x0E4 | `GearDownshiftRPM` | +0x170 | `CanCrush` |
| +0x064 | `FrontWheelFrictionFwd` | +0x0E8 | `GearSlipRPM` | +0x174 | `UseIkarugaShape` |
| +0x068 | `FrontWheelFrictionSide` | +0x0EC | `TorqueFactorAtMinRPM` | +0x178 | `MaxSlope` |
| +0x06C | `FrontEmergencyBrake` | +0x0F0 | `TorqueFactorAtMaxRPM` (see below) | +0x17C | `PitAttack` |
| +0x070 | `FrontBrake` | +0x0F4 | `ClutchDelayTime` | +0x180 | `PitDefence` |
| +0x074 | `FrontRev180FrictionMulti` | +0x0F8 | `RearToFrontTorqueDistrib` | +0x184 | `PitNearWheelFrictionMulit` |
| +0x078 | `RearWheelRadius` | +0x0FC | `DonutSidePower` | +0x188 | `PitFarWheelFrictionMulit` |
| +0x07C | `RearWheelSuspStrength` | +0x100 | `DonutBoost` |  |  |
| +0x080 | `RearWheelSuspDamp` | +0x104 | `HandBrakeExtraBoost` |  |  |

The reader reads the key `TorqueFactorAtMinRPM` twice, the second time
into +0xF0. +0xF0 is taken to be `TorqueFactorAtMaxRPM`, which the shipped
data names (Inferred). This only matters when the table's version differs
from the program's. +0x170 to +0x178 are enums (`BoolEnum`,
`MaxSlopeEnum`).

### Handling at run time

The car keeps its simulation at +0x158. `CarSim_ApplyHandling`
(0x8219BCA8) copies a record into it. It does not copy the whole record,
only these fields (Traced):

| Simulation | Record field |
|---|---|
| +0x180 | `MaxSpeed` |
| +0x184 | `ReverseMaxSpeed` |
| +0x188 | `SteerSpeed` |
| +0x18C | `SteeringInertia` |
| +0x190 | `HighSpeedSteerLoss` |
| +0x1A4 | `SteerMaxAngle` |
| +0x1B4 | `HiSpeedGrip` |
| Each wheel +0x114, +0x110, +0xFC, +0x100 | `*Brake`, `*EmergencyBrake`, `*WheelFrictionFwd`, `*WheelFrictionSide`; front wheels (wheel +0x120 set) take the front fields, the rest the rear |

Then each wheel's grip cap (+0x104) is set to the largest of its brake,
emergency brake and two frictions (and its +0x118, -1 from the wheel's
build), times the larger of 1 and wheel +0x11C (its axle's
`*Rev180FrictionMulti`, set at the wheel's build 0x8219EF90), times the
larger of 1 and `HiSpeedGrip`. The only reader is the wheel step
(0x8219FB08): it multiplies the wheel's stored coefficients (+0x10,
+0x14) by the cap, works them out, and stores them divided by it again,
so the cap cancels out of the coefficients. (Traced)

Last, a tail call sets up the car's drive (+0x94) from the same record
(0x821A0390, called with the drive, the record and the car; Traced). It
reads `EngineTorque`, both `TorqueFactor`s, `RearToFrontTorqueDistrib`
(each rear wheel's share 2 x it over the rear wheels' number, each front
wheel's 2 x (1 - it) over theirs), `GearRatioPrimary`, `GearRatioReverse`
(stored negated), `GearRatio1` to `5`, `GearUpshiftRPM`,
`GearDownshiftRPM`, `GearMinRPM`, `GearOptRPM`, `GearMaxRPM`,
`GearSlipRPM` and `ClutchDelayTime`. It also starts the gearbox over: the
clutch timer (+0x0) at 0, first gear (+0x4) and the engine at
`GearMinRPM` (+0xC), as the engine step 0x821A0528 reads them.

### Where a wheel's spring runs

The wheel set-up (0x8219EF90) moves the wheel node's matrix by the axle's
`*WheelSuspCmpLength` along the node's own up, and the wheel casts and springs
down that line (0x8219F2D0, 0x8219F510). The mean of those tops, plus
`CenterOfMassOffset`, is the car's centre of mass (0x8219BABC). (Traced) It
matters where a node leans: a motorbike's front one, with its fork
([gaps/motorbike-half-push.md](gaps/motorbike-half-push.md)).

### Who drives decides the handling

`CarPhys_PostStep` (0x8218A6F0, vtable +0xD0) runs for every car after
each physics step (0x82153238 walks the world's actors). (Traced)

1. It asks for the car's driver (0x8229C958, the driver's seat only). With
   no driver, nothing changes.
2. It checks the five player records at 0x831345C8 (0x620 bytes apart). If
   a player's focus object (+0x200) has the car as its object (+0x14), a
   player is driving it.
3. A player-driven car that is on the AI handling (flag +0x15C) gets its
   own `_CarPhysicsV2` record applied again, and the flag is cleared.
4. An AI-driven car that is not yet on it copies its record
   (`CarPhysRecord_Copy` 0x8218A880) and overwrites fields with constants
   (`CarPhysRecord_SetAiDefaults` 0x82188B08). It applies the copy and
   sets the flag.

The constants the AI copy uses, for the fields that `CarSim_ApplyHandling`
reads (Traced; values from the program's constants):

| Field | AI value | Field | AI value |
|---|---|---|---|
| `MaxSpeed` | 200 | `FrontBrake`, `RearBrake` | 5 |
| `ReverseMaxSpeed` | 50 | `FrontEmergencyBrake`, `RearEmergencyBrake` | 1 |
| `SteerSpeed` | 1 | `FrontWheelFrictionFwd`, `RearWheelFrictionFwd` | 0.05 |
| `SteeringInertia` | -1 | `FrontWheelFrictionSide`, `RearWheelFrictionSide` | 2 |
| `HighSpeedSteerLoss` | 0 | `HiSpeedGrip` | 1.5 |
| `SteerMaxAngle` | 1 | | |

Through 0x821A0390 the copy's engine fields take effect too (Traced):
`EngineTorque` 300, the gear ratios (`GearRatioPrimary` 5, `Reverse` 1,
`1` to `5`: 2, 1.4, 1, 0.6, 0.4), the rpm points (max 8000, min 1000,
opt 5000, upshift 7000, downshift 3000, slip 2000), both torque factors
(1) and `ClutchDelayTime` 0.5. `RearToFrontTorqueDistrib` is not set, so
the drive shares stay the car's own. The copy also replaces
`SteerMaxVisualAngle` (1), `Mass` (2500) and the suspension strengths (50)
and damps (2), but nothing on this path reads those (Traced). Whether any
other code reads the applied copy is Open; the copy lives on the stack.

Bikes run the same class (vtable 0x820C8560), so they switch too.

### A player's character aboard

With one in any seat the car's input handler shapes its steering
(0x82189AC8) and its step (0x8219EBF0) adds damping and a low-speed steering
boost (0x8219D0B8), from `LinearDampening`, `AngDampeningX` to `Z` and
`LowSpeedSteerBoost`. (Traced) Ported, but for its handbrake slide:
[gaps/player-aboard-steering.md](gaps/player-aboard-steering.md).

### Other car slots

- `CarPhys_UpdateUpsideDown` (0x8218A560, from 0x8218ABA0, +0xC8): when
  the flip test (+0x9C, 0x82189A00) holds, the up axis points down, and
  the speed squared is under 0.04, it posts event 5 for the car to the
  queue at 0x8322DA60 (0x82161C80). Once the car is no longer flipped, it
  posts event 6. It does nothing while over a tenth of it is under water
  (the main body's +0x50, kept by 0x821A7608). (Traced)
  Event 5 gives the car a 5 s timer (0x82281FA8; event 6 takes it off);
  run out, the car is damaged to half a point under its `TickDamage`
  threshold (0x822807E8) and burns out. The queue's other readers
  (0x82206128, 0x8235EFA0) only act on event 0. An AI mind in a flipped
  vehicle counts the time (+0x3A4, 0x822BBAB8), but nothing was found
  that reads it, so its riders stay until the wreck. (Traced) Ported:
  `durability.rs` `OnRoof`, `combat.rs` `burn_upturned`, checked by
  `--roof-check`.
- `CarPhys_IsMovingBackward` (0x82189998, +0x13C): it has a simulation and
  its forward speed is under 0. (Traced)
- `CarPhys_PickWheel` (0x8218ABE0, +0x70): scores each wheel 10 when its
  +0 is positive, doubled when its +0x48 flag is clear, and returns the
  best (Traced; what the score means is Open).
- `CarPhys_SetKeyframe` (0x8218AFB8, +0x108) and `CarPhys_StepKeyframe`
  (0x8218B170, +0x10C): keyframed motion. The velocities are worked out
  from two positions over the frame time and played back by
  `Keyframe_Interpolate` (0x82187020). (Inferred: used for scripted moves.)

### Contacts

`CarContact_PointAdded` (0x8219B038) runs when the car's body touches
another (Traced):

- Bodies of kind 6 or 7 are ignored.
- When the other body's actor is a car (kind 2), `CarContact_PostCarHit`
  (0x8219B2E8) runs. If this car is moving fast enough and closing on the
  other, it posts physics event 0x39D42118 for the other car, with the
  contact point relative to it.
- Otherwise `CarContact_SetFrictionScale` (0x8219B1F8) adds a contact
  property (0x18) holding 1 and 2, swapped by which side is this car.
  Type 0x18 is the physics library's mass changer (profiler tag
  `TtSetMassChang`; see [contact-dispatch-and-soft-contacts.md](contact-dispatch-and-soft-contacts.md)):
  the car's side gets 1, the prop's 2. Inferred: the prop is felt at half its mass.

`PhysicsEvents_Post` (0x821A07D0) is the queue for those events: 32
entries of 20 bytes at 0x8322D788. The event handler 0x82205620 reads it.

**Who reads 0x39D42118 (round 68).** Two code sites build the constant.
One is the poster. The other is the car class's vtable slot +0xEC
(0x820C864C in vtable 0x820C8560), `CarPhys_OnPhysicsEvent` 0x82189F38,
which the event handler calls on the struck actor. Traced:

- Any other event id is ignored. So is a car with no drive state
  (actor +0x158).
- It takes the event's vector (+0x08..+0x10, the contact point relative
  to the struck car) and dots it with the chassis's third axis (body
  +0x100..+0x108, its forward axis, **Inferred**). Above 0, it sets the
  drive state's byte +0x280 to 1 (hit in the front half), else to 0.
- It copies +0x278 into +0x27C, which restarts a timer at its full
  length.

The readers of +0x27C and +0x280:

1. **`CarDrive_Step` 0x8219BDC8** (the car's per-step drive, which runs
   the tyre steps 0x8219F510, 0x8219FB08 and 0x8219FE80):
   - with t = +0x27C ÷ +0x278, it forms w = 1 − (1 − t)³;
   - for each of the two axles it picks a gain:

     | Axle (loop index) | Byte +0x280 | Gain |
     |---|---|---|
     | 0 | 1 (hit in front) | +0x210 |
     | 0 | 0 | +0x20C |
     | 1 | 1 (hit in front) | +0x20C |
     | 1 | 0 | +0x210 |

     Which axle index 0 is (front or rear) was not traced.

   - The rest of that block is vector code.
2. **The push** (0x8219C518) replaces one factor of its force with 0
   while +0x27C is over 1e-4 (0x820B7A44).
3. **The car action** (0x8219EBF0) passes +0x27C into a vector block.

**Round 69 answers.** Traced:

- **Timer length.** `CarDrive_Init` 0x8219B5A0 sets +0x278 to **1.0 s**
  (and +0x27C, +0x270 and +0x274 to 0) when the car's drive is built.
  The handler's reset therefore starts a 1 s timer.
- **Countdown.** `CarAction_Step` 0x8219EBF0 sets +0x27C to
  max(+0x27C − dt, 0) every physics step, before it calls the drive step
  and the push. In the same block it also stores +0x174 (the level speed
  × 0x820B7744) and +0x16C.
- **The gains are the PIT manoeuvre's.** `CarDrive_Init` copies the
  `_CarPhysicsV2` record's last four fields:

  | Record offset | Field (schema 0x823EB210) | Default | Drive state |
  |---|---|---|---|
  | +0x17C | `PitAttack` | 1.0 | not copied; see below |
  | +0x180 | `PitDefence` | 1.0 | +0x214 |
  | +0x184 | `PitNearWheelFrictionMulit` | 0.0 | +0x20C |
  | +0x188 | `PitFarWheelFrictionMulit` | 0.0 | +0x210 |

- **How they apply.** In `CarDrive_Step`, each axle's friction force
  (from 0x821A08D8, applied to the chassis through its vtable +0x4C) is
  scaled by gain × w + (1 − w). Here w = 1 − (1 − t)³ and t is the time
  left ÷ 1 s. Right after a hit the axle takes the full multiplier, which
  is 0 by default, so it has **no grip**. The grip comes back along the
  cubic over 1 s.
- **Which axle gets which.** Hit in the front half: axle 0 takes `Far`
  and axle 1 takes `Near`. Hit in the back half: the reverse.
  **Inferred** from the names: axle 0 is the rear. The near wheels are
  then the end that was hit.
- **Who can PIT whom** (`CarContact_PostCarHit` 0x8219B2E8):
  - The attacker's +0x18 (its attack value) and the target's drive
    +0x214 (`PitDefence`, −1 when it has no drive state) must both be
    0 or more.
  - The attacker must move faster than √30.8642 m/s (20 km/h).
  - With va and vb the two velocities, (attack × va − defence × vb) · va
    must be over 1e-4.
  - **Open:** where the attacker's +0x18 comes from. **Inferred:**
    `PitAttack`.

**Inferred:** a car struck from in front or behind loses the grip of one
or both axles for a moment and has its push held at 0 while the 1 s
timer runs. This is the PIT manoeuvre.

The tank reads of +0x280 (0x821A4F10, 0x821A53E0) are a different
structure: an array of 0x80-byte entries. They are not this flag.

### The bumper shape (2026-12-15)

Traced: a `PHY2` shape flagged 0x28 (bit 3) goes on another layer than the
rest of its body, and which one depends on the body's preset
(0x8216C308). On a building or a prop it is foliage (layer 19); on a
`VEHICLE` it is **layer 11**, whose filter row is 0x0E3DBB01: it meets
layers 0, 8, 9, 11, 12, 13, 15, 16, 18 to 21 and 25 to 27, and neither
terrain and buildings (1 to 7) nor 14 and 17. So it is a low box that
pushes loose props, people and other vehicles, and rides over kerbs and
slopes as if it were not there.

From samples: 38 of the 107 vehicle models the alpha reads have one (30
ground vehicles, 8 bikes); no wreck body has one.

Ported: `VehicleSpec::bumpers`, `collision_layers::BUMPER_LAYER`, and the
contact filter in `m2_engine::physics`, which has it meet no keyed static
but a fixed prop.

## Damage and handling

No damage path changes how a car drives (Traced, call graph):

- In 0x8219B500 to 0x821A0C00 (the car simulation), only two functions are
  called from outside 0x82180000 to 0x821A8000 (this block):
  - `CarSim_PlaceWheels` (0x8219EE98), from 0x824157E0;
  - `PhysicsEvents_Post`, from the event handler.
- `CarSim_ApplyHandling` has one caller, the driver swap.

A car's health therefore changes its handling only by ending it: a wreck
is rebuilt as a wreck (0x821831B0). This agrees with [flight.md](flight.md), which found no damage spin for
helicopters. Vector code inside
the wheel and drive steps (0x8219F2D0, 0x8219F7C0, 0x82189FB0) is not
decoded, so a health read there cannot be ruled out. They are not called
from damage code.

## Water

The water action (0x820C95BC) holds a set of hull points (+0x2A8 of them,
0x50 bytes each). The port already covers sinking (`durability.rs`,
0x821A7608, 0x821A7A90, 0x821A7ED0). The newly named pieces:

- `Water_Submersion` (0x821A7878): sums a per-point value into +0x2B0
  (Inferred: how wet each point is).
  It uses `Water_BoxCorners` (0x821A7498) and `Water_PointDepth`
  (0x821A6CA0, a water query 0x821D15A0).
- `Water_PostSplash` (0x821A7C70): the fastest wet point, if it is moving
  over 1 m/s, posts a splash through `SplashEvents_Post` (0x821A8150).
  That queue holds 256 entries of 44 bytes at 0x83236258.
- `Water_IsBelowSurface` (0x821A7DD0): re-reads the surface height on
  every sixth call. (Inferred)

## Compared with the port

- **AI handling (ported, 2026-12-02).** `Physics::set_driver` follows
  `CarPhys_PostStep`: an AI driver puts a car or motorbike on the fixed
  values above (handling, tyres and, through 0x821A0390, its engine and
  gears), keeping the rest of its own record. A player taking the wheel
  puts its own record back; an empty driver's seat changes nothing. Each
  swap starts the gearbox over (first gear, clutch free, idle rpm). The
  alpha calls it wherever an AI drives (traffic, road traffic, paths,
  pursuers) and at the player's driver's seat. The wheels' grip cap needs
  no port: it cancels out of the coefficients the port works out.
- **Upside-down events 5 and 6.** Ported (see `CarPhys_UpdateUpsideDown`
  above).
- **Car-on-car hit event 0x39D42118 (the PIT manoeuvre).** Ported
  (`m2-engine` `tuning.rs` `PitTuning`, `physics.rs`
  `Physics::strike_cars`):
  - the hit test, with `PitAttack`, `PitDefence` and 20 km/h, on every
    car body to car body contact after the step, with both cars'
    velocities from before the step (Rapier's first step in contact has
    already evened them out; Havok's contact callback runs before its
    solve);
  - on the struck car, the front/back flag and a 1 s timer that counts
    down by dt before the drive;
  - while the timer runs, the engine's push is held at 0 with no player
    aboard, as 0x8219C518 has it
    ([car-push-with-no-player.md](gaps/car-push-with-no-player.md)). The
    port holds the player's wheel drive then too: its own, **Inferred** (no
    read of the timer was found in 0x8219C7A8);
  - each axle's friction push is scaled by gain × w + (1 − w), with
    w = 1 − (1 − t)³ and the `PitNear`/`PitFar` multipliers (default 0)
    swapped by the flag.

  Disassembly of 0x8219C518 (round 70): the push's size is
  clamp((+0x180 − +0x174) ÷ (+0x180 × k), 0, 1) × +0x178 × … and the
  whole of it is multiplied by 0 (0x820BAF14) while +0x27C is over 1e-4
  (0x8219C6D4..0x8219C70C), else by 1 (0x820BAEE8).

  Measured by unit tests: just after a hit both axles' friction is 0;
  after 0.5 s it is 0.125 of normal; after 1 s it is normal. A car
  rammed from behind at 10 m/s has its timer at 1.0 s, struck in its
  back half; one rammed at 5 m/s (under 20 km/h) is not struck.

  Still invented: a car held against another while closing keeps
  restarting the timer (the 360 tests only new contact points); a
  wrecked or held car neither strikes nor is struck.
- **Two cars meeting head on.** Measured in the original, up to 37 m/s
  closing they stay down and from 45 they are thrown; what in its solver
  decides it is not read. The port's rule for it is **invented**
  (`physics.rs` `Physics::watch_head_ons`). From the code (0x8260B550): a
  wheel's ray that starts inside another car's hull doesn't hit it
  (`hulls_around_wheels`; from 41 m/s head on it still stands there,
  **invented**, to keep the throws). See
  [gaps/head-on-crashes.md](gaps/head-on-crashes.md).
- **Record offsets.** The port reads fields by name hash, so the offsets
  above are for reference only.

## Open

- Base slots not yet read: +0x18 (0x82181898), +0x7C / +0x80 (0x82181000,
  0x82181058), +0x98, +0xAC to +0xB4, +0xCC, +0xE8, +0xF0, +0x118 (most
  are cited elsewhere with partial roles).
- The jet's four update parts and kind 15's class.
- The car's +0xC4 (0x82189FB0) and the wheel steps 0x8219F2D0 and
  0x8219F7C0 (vector code).
- The name of event 0x39D42118.
- The helicopter collision listener at 0x820C94A8 (0x821A10E8, 0x821A1548,
  0x821A1928, 0x821A1C40) posts sound hashes 0x22376F6E / 0x22176F6E; its
  owner is not confirmed.
