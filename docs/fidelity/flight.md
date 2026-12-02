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
surface found. The float springs then ease toward that. Traced. The
port's still sea makes this the sea level; it matters only for waves and
inland water.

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

## Port checklist

1. Helicopters and boats: nothing to add. No damage spin exists. Waves
   or inland water would use the highest-water grid.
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
