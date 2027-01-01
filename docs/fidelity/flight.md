# Flying and floating: helicopters, boats and the strike planes

This page checks the player's helicopter and boat handling against the
360 program and maps the one part not yet traced: how a strike plane
flies its path after it is laid.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `flight-2026-12-02`).

## Already in the port

The vehicle port already follows the 360 code for both, and cites it:

| What | 360 | Port |
|---|---|---|
| Helicopter step: stick, lift, pull to the asked speeds, turn rate | 0x821A38F0, 0x821A2C28, 0x821A25E0, 0x821A28F8, 0x821A2990 | `physics.rs` `fly_helicopters` |
| Rotor spin-up (0.25 a second), wind-down (0.99, 0.975, wrecked 0.925 per sixtieth) | 0x821A2150 | `physics.rs` |
| Ceiling: lift fades from 500 m at 0.01 a metre | 0x821A25E0 | `physics.rs` |
| Bank into a slide; turbulence; noise | 0x821A3210, 0x821A31FC, 0x821A1DC0, 0x821A2F00 | `physics.rs` |
| `MinAltitude`, `BankSpeedLimit`, `MaxRollBank`, `BankYawAmplification` | schemas 0x823EF200, 0x823EBFA0, 0x823EC220 | `tuning.rs` |
| AI pilots, landing | cited in the modules | `heli_pilot.rs`, `heli_land.rs` |
| Boat float springs, drag, engine, the record's defaults | 0x82199548, 0x8219A390, 0x82199EA8, 0x82198FF8, 0x823EA868 | `physics.rs` `float_hull`, `boat_drag` |
| Wrecked boats sink (no boat action under 0.01 health) | 0x82188158, 0x821831B0 | `physics.rs` |
| Strike path laid (five points, climbing one in four past the mark) | 0x823158D0, 0x82392AE8 | `strikes.rs` |
| The plane's spawn and exit point | 0x82392940, 0x82391F48 | see [factions.md](factions.md) |

## No damage spin

Inferred: a damaged helicopter does not spin. The helicopter step
(0x821A38F0) and the rotor (0x821A2150) take no damage input other than
"wrecked". A wrecked helicopter's rotor winds down at 0.925 per sixtieth,
and with it the lift, so it falls. That is what the port does. No
spin, tail or autorotation names were found in the program's strings.

## Boats: the water under the hull

`Boat_HighestWaterOnGrid` (0x82199D40), from the float step 0x82199548:
over a grid of points laid from a corner along two edge steps (n × m), it
probes the water at each with a 0.05 m probe and keeps the highest
surface found. The float springs then ease toward that. Traced. The grid
and the five waves are ported: `physics.rs` `float_water` keeps the highest
`sea::surface` over each float's grid, from the level `float_boats` gives it
at each point: the sea's, or a river's or pool's off the water heights where
that is higher ([gap note](gaps/boats-on-inland-water.md)), and none in a
cell the water heights call dry ([gap note](gaps/sea-below-sea-level.md),
that rule inferred).

## Strike planes (`AirstrikePlane_Step` 0x823927D8)

Each plane has a record in table 0x836567A0 (registered by
`CompTable_RuntimeAirstrikeAirplane` 0x823C28C8). Its first word is a
state. Traced:

| State | What it does | Function |
|---|---|---|
| 1 | starts a leg (spawn sound, cited in `spawn_sound.rs`) | 0x82393010 |
| 2 | flies the curve | `AirstrikePlane_FlyCurve` 0x82393FC0 |
| 3 | the run-in, looking for its target | 0x82393A70 |
| 4, 5, 8 | flies straight; 5 is dropping | `AirstrikePlane_FlyStraight` 0x82394890 |
| 6, 7 | the lead-in to the path | `AirstrikePlane_FlyLeadIn` 0x82394C58 |

A plane whose health is under 0.01 is removed (`AirstrikePlane_Remove`
0x82395D88). States 1 and 3 only run when time passes.

**The curve** (state 2). Traced:

- The path's points are taken two segments at a time: three points and
  their tangents. The tangents are the differences of the neighbouring
  points, as the path setup (0x823945C8) stores them.
- The plane runs along the Hermite curve through them. The curve's
  parameter goes from 0 to 2 over the pair.
- Each step the parameter advances by speed × dt ÷ the pair's length, as
  measured in 16 pieces (0x821B3728).
- `Hermite_AdvanceByDistance` (0x823954F0) then walks the curve in
  0.05 steps of the parameter, so that the plane moves exactly speed × dt
  along it.
- The plane faces along the curve's tangent (`Hermite_Tangent`
  0x8216D8E8).
- **Bank:** 0.3 × the heading's change per second. The bank moves at
  most π × dt a step and is held to ±0.7 × 90° (±63°).
- When the parameter passes 2, the next pair starts. When none is left,
  the plane goes to state 4.

**Straight** (states 4, 5, 8). Traced:

- The plane flies along its facing at its record's speed. Its bank eases
  back to level at up to 90° a second (bank under 0.1 rad is left as it
  is).
- In state 4, once its path has crossed the drop point in both x and z,
  it switches to state 5.
- In state 5 it drops its load. One drop every interval (record +0xC,
  timer +0x10) until the count (+8) runs out. Each drop is recorded for
  the scripts through 0x82309000.

**Lead-in** (`AirstrikePlane_PlaceLeadIn` 0x82394E88, then state 6 or 7).
Traced:

- The plane is placed back along its first direction by speed × the
  lead-in time.
- If that point is outside the map, it is pulled back inside the map's
  bounds (0x836321FC to 0x83632210) less 1.5 × the plane's size (20 m
  when it has none).
- The lead-in time is shortened by the same share.
- It then flies straight for that time. From state 6 it goes to state 4,
  with its course and drop-point heights set to its starting height
  + 10 m. From state 7 it goes to state 2 (the curve).

**Leaving.** A plane whose next position is outside the map less its size
(`AirstrikePlane_InsideMap` 0x82395308) is handed to queue 0x8357F9B8.
Inferred: removed. So planes fly on until they reach the map's edge.
Traced. That answers what `strikes.rs` leaves open, where it had the
aircraft vanish at its path's last point.

`AirstrikePlane_ScriptInfo` (0x82355B88) gives the scripts a plane's
position, its heading in degrees and its record's count (+8).

## Helicopter and boat check (round 79)

Round 79 (2026-12-03) checked both flight models against the port
again, part by part, and named the step functions (tag
`r79-2026-12-03`). The port's `physics.rs` (`Rotor::spin`, `Rotor::fly`,
`float_hull`, `boat_drag`) follows the 360 in everything below except
where a part is marked not ported or Open. Round 79 found three gaps:
the dunked rotor, the water each float stands in and the water's height.
All three have been ported since ([GAPS.md](GAPS.md) rows 28 to 30), the
two water ones for rivers and pools too
([gap note](gaps/boats-on-inland-water.md)).
Round 80 added another, the idle rotor's 5.0 lift, which is ported only
in part (see below).

### Helicopter

- **Inputs** (`HeliPhys_OnInput` 0x8218C018). The four stick values
  arrive as messages:
  - 0xE6FA6B1B: lift, +0x28;
  - 0x30FBBF64: yaw, +0x2C;
  - 0x330850A1: ahead, +0x30;
  - 0x11C78A3C: sideways, +0x34;
  - 0x6C5F1491: clears all four.

  A non-zero value wakes the body. Traced.
- **The step** (`HeliSim_Step` 0x821A38F0). It runs only when time
  passes. In order:
  1. the empty helicopter's wobble (0x821A1DC0): smooth noise on its
     stick, 1/4 to 1/2 ahead, up to 1 either way across, 1/4 to 1/2
     down, while it has been on the ground 0.5 s or less. Only with
     **no driver**: +0x68, which every update sets from `GetDriver`
     (0x8218C370 and the set-up 0x821A3278, both through 0x8229C958).
     The port had it on AI pilots and not on empty ones: each AI
     helicopter was pulled down by 0.25 to 0.5 of its stick, and an
     empty one hung still;
  2. the rotor (`HeliSim_SpinRotor` 0x821A2150);
  3. the state and the air/ground timers (`HeliSim_UpdateState`
     0x821A2010);
  4. the tilt (0x821A2C28), only while the rotor turns at all;
  5. lift, pull and yaw (0x821A25E0);
  6. turbulence (0x821A2F00).

  Traced. The port runs the same order.
- **Rotor.** The rates are 0.25 a second up, and these shares kept each
  1/60 s:
  - 0.99, or 0.95 under 0.1 of full speed, idling on the ground;
  - 0.975 with the descent held;
  - 0.925 wrecked.

  The port has all of these. Two more cases, Traced:
  - **State 2** keeps 0.99 a 1/60 s whatever the stick says. Round 80:
    nothing sets it. The state (+0x44) is written only by `HeliSim_Init`
    0x821A3278 (0) and `HeliSim_UpdateState` (0, 1 or 3), and a sweep of
    the whole program for a store of the number 2 at +0x44 finds no
    helicopter code. Traced: state 2 is dead in the shipped game, so
    there is nothing to port.
  - **A lift input of exactly 5.0** sets the rotor straight to 0.95. Lift
    needs a full rotor, so this holds the blades turning without
    climbing. Round 80: only the AI's idle helicopter sends it (see
    below).
- **Who sends which lift (round 80).** Eleven places build the lift
  message (0xE6FA6B1B). Apart from the stick handler itself
  (`HeliPhys_OnInput`) and a second vehicle class's copy (0x8218DB60),
  they are:
  - **The player** (`HeliInputCtl_Update` 0x824307C0): the two lift
    triggers' difference, held to -1..1.
  - **An idle AI helicopter** (`TaskHeliIdle_Think` 0x822AF0E0): its
    other three sticks at 0, and a lift of **-1**, so a helicopter that
    sits idle on the ground spins its rotor down. The lift is **5.0**
    instead in two cases:
    - its goal's `MaintainRotorSpeed` is true (goal kind 0x11, read by
      `lua_ParseGoal_Kind11` 0x8230E700 into the goal's +0x1C byte);
    - it is in a world list of kind-3 entries (the list at +0x11400 of
      the world record) whose entry has its +0x38 top bit set
      (`Heli_FindHoldEntry` 0x822C2488). What that list holds is Open.
      A helicopter that was in the list and has left it ends the task.
  - **Takeoff** (`TaskHeliTakeoff_Think` 0x822AF2F8): lift 1.0 until it
    is 10 m up, then 0.
  - **Hover and flying to a point** (`Heli_LiftToHeight` 0x822D3288,
    `Heli_FlyToPoint` 0x822D3798, `HeliIdle_HoverStep` 0x822AEC78): a
    height controller. The lift is 0.5 × the height error plus 25 × the
    error's change, held to -1..1. A flag (+0xD0 bit 0x40) scales it by
    +0xC4. The idle hover adds a random lift and sideways stick in
    -0.5..0.5 and -1..1 every 0.5 s.
  - **Landing** (`Heli_LandDescent` 0x822D4848): -1 under 0.2 m.
    Higher up, -(0.1 + min(((h - 0.2) × 0.1)², 0.9)), at most -0.5.
    `TaskHeliLand_Think` 0x822AF3D8 ends with lift -1.

  Traced. Ported in part: the rotor holds 0.95 on a lift of 5.0 without
  climbing (`KEEP_ROTOR_LIFT`; test
  `a_lift_of_five_holds_the_rotor_at_0_95_without_climbing`), and the
  port sends it (`HeliPilot::rest`) only for a delivery told to land,
  once it has landed and let go with no home to fly to, when its goal or
  deploy says `MaintainRotorSpeed`. Not ported: any other idle
  helicopter, the hold-entry case and the settle-height branch. GAPS row
  34.
- **In the water.** `HeliSim_UpdateState` puts the helicopter in
  state 3 when its physics actor's water value (+0x50) is over **0.25**.
  That value is written by the water action from the share of its hull
  points under the water (`Water_ActionStep` 0x821A7608, 0x821A7ED0). In
  state 3:
  - the rotor winds down at 0.925 a 1/60 s, as if wrecked;
  - the lift-and-pull step (0x821A25E0) does nothing.

  So a helicopter that settles more than a quarter into the sea drops
  its rotor and cannot climb out. Corrected (round 81, decompile of
  0x821A2010): the state step rewrites the state only when it is not 2
  or 3, so state 3 is never left; and it is entered only with the rotor
  turning and the object not reduced (+0xD4's +0x15). Ported (`Rotor`'s
  `dunked`; the share is the alpha's box test, `Game::sink`).
- **Tilt to move, yaw rate, ceiling, bank.** These are the VMX steps the
  port already reconstructs: the roll and pitch asked from stick and
  speed; the yaw rate blended from `LowSpeedYawRate` to `YawRate` and
  down by `HighSpeedYawLoss`; lift fading from 500 m over 100 m; the bank
  share (`HeliSim_BankShare` 0x821A3210). The scalar parts re-read this
  round agree:
  - bank = clamp((speed − `BankSpeedLimit`) / (`MaxSpeedFwd` −
    `BankSpeedLimit`), 0, 1) × `MaxRollBank`;
  - only while the sideways and yaw inputs do not oppose (their product
    > −1e-4).

  The VMX parts were not re-derived.
- **Landing.** The player's helicopter has no landing logic of its own.
  Touching anything starts the ground timer (contacts counted by
  0x821A2010). After 0.5 s on the ground with no climb held, the rotor
  winds down. AI landings are `heli_land.rs`. Traced.

### Boat

- **Thrust, turning, planing.** Engine, brake, helm, lean, bow lift, the
  low-speed and high-speed spring sets, the drag and the handbrake all
  match the port (`Boat_InitSim` 0x82198FF8 copies the record;
  `Boat_PlaceFloats` 0x82199328; `Boat_SampleWater` 0x82199548;
  `Boat_FloatSprings` 0x82199EA8; `Boat_Steer` 0x8219A390).
  - Planing: each float has a slow and a fast point (record heights
    +0x74 and +0x7C), blended by speed ÷ `MaxSpeed`. The spring
    strengths and lengths blend the same way.
- **The water a float stands in.** For each of its four floats the
  boat lays a grid of `NumSamplesPerSpringX` × `NumSamplesPerSpringZ`
  points. Both counts default to 1. The grid starts at the float and
  spans half the beam and half the length inward. The float takes the
  highest water found at any point (`Boat_HighestWaterOnGrid`
  0x82199D40, 0.05 m probe), then eases towards it
  (`SpringWaterSmoothing`). Ported: each float samples its own grid, sized
  by `tuning.rs` `BoatFloat::samples`, and eases towards the highest
  surface on it (`physics.rs` `float_water`; test
  `each_boat_float_stands_in_the_highest_water_of_its_own_grid`, which
  compares it with `sea::surface`), a river's or pool's as well as the
  sea's ([gap note](gaps/boats-on-inland-water.md)).
- **The water height itself** (`Water_HeightAt` 0x821D15A0, which
  the floats and the water action's hull points use).
  - It finds the water body under the point (0x821D28D8).
  - It refuses a point more than the summed amplitude (0.8022 m) above
    the level.
  - It then adds waves in table order **while the next wave's amplitude
    is over 0.05 m**. That is the first five waves (wavelengths 14.52,
    12.24, 6.54, 6.06 and 5.04 m), up to 0.444 m in all.
  - Each wave adds −A cos(k (sin a x + cos a z) − ω t).
  - A caller can ask for one more term (`WaterSurf_HeightAt`, a moving
    surface); boats and hull points do not.

  `Water_SampleHeight` 0x821D1498, with the first wave only, is just
  the cheap gate of `Water_IsBelowSurface`. Traced. Ported: the boats'
  floats read `sea.rs` `surface`, the first five waves (test
  `the_surface_adds_the_first_five_waves`); `height`, the first wave only,
  stays for the gate. The level under each point is `water_at`'s
  (`physics.rs` `float_boats`), rivers and pools with it (test
  `a_boat_floats_on_a_river_above_the_sea_as_on_the_sea`). It differs
  between water and dry points, where ours never goes under the sea's level
  ([gap note](gaps/boats-on-inland-water.md)).
- The record's `ShallowDepth`, `ShallowLinDamp`, `fShallowAngDamp` and
  `FlipOnLandEnable` are read by the schema. Their consumers were not
  found this round (Open).

## Port today (2026-12-09)

`strikes.rs` flies a flyby's jet as the 360's strike planes fly:

- From the 360 code: the Hermite curve through its five points two
  segments at a time, its parameter going at speed ÷ the pair's length
  (16 points), walked at constant speed; the next pair from where it is,
  with the old end tangent; the mark reported once the first pair is
  flown (the plane's callback at the pair change).
- From the 360 code: the bank (0.3 × the heading's change a second, at
  most π a second, held to ±63°), the nose along its way (heading and
  climb), then straight on along its nose with the bank easing back at
  up to 90° a second, gone once outside the map (±4096 m, the
  hibernation grid's half-size 0x820D74FC) less 20 m.
- Inferred: the first pair's tangents are the differences of its points
  (state 1, 0x82393010, which reshapes the path against what is in the
  way, is not ported); the heading's change is taken the short way round;
  the bank's sign about the nose.
- From the 360 code (2026-12-28): the start kept inside the map, and the
  whole path raised over the ground and the objects at its start, before
  it flies ([gap note](gaps/strike-fuses-and-flyby.md)).
- Not ported: state 1's path checks and lead-in, state 3, the drops of
  states 4 and 5 (the port's strikes drop through the scripts' own
  ordnance calls), a plane's size from its model (20 m used).

## Port checklist

1. Helicopters and boats (round 79): the water items and the dunked-rotor item are ported; see the port queue in [GAPS.md](GAPS.md) rows 28 to 30. Row 34 (round 80: the 5.0 lift) is ported only for a landed delivery, without the hold-entry case or the settle-height branch. No damage spin exists.
2. Strike planes:
   - fly the Hermite curve through the path, two segments at a time, at
     constant speed;
   - bank 0.3 × the turn rate, changing at most π per second, held to
     ±63°, easing back to level on straight legs;
   - after the curve, fly straight and drop over the drop point, one
     drop per interval;
   - fly on until outside the map (less the plane's size), then remove;
   - place the lead-in back along the first direction, kept inside the
     map less 1.5 × size.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x8218C018 | `HeliPhys_OnInput` | Stick messages |
| 0x821A38F0 | `HeliSim_Step` | The helicopter step's order |
| 0x821A2150 | `HeliSim_SpinRotor` | Rotor spin rates |
| 0x821A2010 | `HeliSim_UpdateState` | State (3 = in the water), air/ground timers |
| 0x821A3278 | `HeliSim_Init` | Zeroes the sim; the only other writer of the state |
| 0x824307C0 | `HeliInputCtl_Update` | Player lift: trigger difference, -1..1 |
| 0x822AF0E0 | `TaskHeliIdle_Think` | Idle lift -1, or 5.0 to keep the rotor turning |
| 0x822C2488 | `Heli_FindHoldEntry` | World list entry for this helicopter, its flag |
| 0x8230E700 | `lua_ParseGoal_Kind11` | `MaintainRotorSpeed` into the goal's +0x1C |
| 0x822AF2F8 | `TaskHeliTakeoff_Think` | Lift 1 until 10 m up |
| 0x822D3288 | `Heli_LiftToHeight` | Height controller, 0.5 and 25 |
| 0x822D3798 | `Heli_FlyToPoint` | Fly to a point: steer, speed, height |
| 0x822AEC78 | `HeliIdle_HoverStep` | Idle hover: random lift and slide every 0.5 s |
| 0x822D4848 | `Heli_LandDescent` | Landing lift by height |
| 0x822AF3D8 | `TaskHeliLand_Think` | Landing task; ends with lift -1 |
| 0x821A3210 | `HeliSim_BankShare` | Bank into a slide |
| 0x821A7608 | `Water_ActionStep` | Water value on the actor (+0x50) |
| 0x82198FF8 | `Boat_InitSim` | Record into the boat sim |
| 0x82199328 | `Boat_PlaceFloats` | Slow and fast float points |
| 0x82199548 | `Boat_SampleWater` | Grid per float, eased |
| 0x82199D40 | `Boat_HighestWaterOnGrid` | Highest water on the grid |
| 0x82199EA8 | `Boat_FloatSprings` | Float springs |
| 0x8219A390 | `Boat_Steer` | Helm |
| 0x821D15A0 | `Water_HeightAt` | Level + first five waves |
| 0x823EA868 | (boat schema) | `NumSamplesPerSpringX/Z`, `Shallow*` |
| 0x823927D8 | `AirstrikePlane_Step` | State switch |
| 0x82393FC0 | `AirstrikePlane_FlyCurve` | Hermite curve, bank |
| 0x82394890 | `AirstrikePlane_FlyStraight` | Straight, drops |
| 0x82394C58 | `AirstrikePlane_FlyLeadIn` | Lead-in |
| 0x82394E88 | `AirstrikePlane_PlaceLeadIn` | Lead-in start, kept in the map |
| 0x82395308 | `AirstrikePlane_InsideMap` | Map bounds less size |
| 0x82395D88 | `AirstrikePlane_Remove` | Removed when destroyed |
| 0x82355B88 | `AirstrikePlane_ScriptInfo` | Position, heading, count for scripts |
| 0x823954F0 | `Hermite_AdvanceByDistance` | Constant speed along a curve |
| 0x8216D8E8 | `Hermite_Tangent` | Curve direction |
| 0x82199D40 | `Boat_HighestWaterOnGrid` | Water under the hull |
| 0x823C28C8, 0x823A6050, 0x823AE048 | `CompTable_RuntimeAirstrikeAirplane`, `CompTable_RuntimeFlightNoise`, `CompTable_FlightNoise` | Table registration |

## Still open

- What state 3 (0x82393A70) looks for before it starts a leg. It is
  cited only for its sound.
- What queue 0x8357F9B8 does with what it is handed (Inferred: removes
  it; the civilians use it too, see [civilians.md](civilians.md)).
