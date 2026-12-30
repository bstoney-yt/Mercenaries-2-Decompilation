# Vehicles a layer has over the ground

Added 2026-12-29. Evidence levels are those of
[the fidelity README](../README.md). Addresses are the 360's.

**Behavioral discrepancy, narrowed in code, not yet played.** AllCon003 asks
her to destroy four anti-air tanks. The third (0x000f9aa3) never came into
play, so the contract could not be finished.

## Why

The port puts a layer's vehicle where the layer has it once there is
something within 1.5 m under its origin (`AUTHORED_FLOOR`, invented), so that
one on a deck does not drop through before the deck has loaded. It had no end
to that wait. Read from the 360's `vz.wad`: this tank is placed tilted 22
degrees with its origin 4.97 m over the terrain. No other placed object has
its origin within 14 m of it, and most of those within 45 m stand about 5 m
lower, on the terrain. The first, second and fourth tanks stand level on
it (within 0.3 m).

## What it does

| | Original | Level | Ours |
|---|---|---|---|
| Where it is put | Its body is built at the object's own place and turn (0x823FDB60, 0x821831B0, 0x82185FE0), nothing reading the ground | Recovered code | The same |
| What it waits for | Waking asks 17 component managers whether the resources their records name are in (`Hib_CanWake` 0x8225A368, [hibernation.md](../hibernation.md)); none of those named there is a physics one | **Inferred** that it waits for no ground (three of the 17 are not named) | A floor within 1.5 m, or, new, that she has been within 100 m (flat) with nothing near her still loading for 1 s, and that dry ground is within 6 m under it (`RAISED_OVER`): all **Invented** |
| Then | It would fall to the ground | **Inferred** from the two above; not measured in Xenia | It falls to the ground |

## Still open

- How the real tank lands: on its tracks or not, hurt or not. The test uses a
  stand-in tank on flat ground.
- Other vehicles of the scripts that the layers have further than 1.5 m over
  the terrain, by the same reading. Whether something the port does not load
  should stand under them was not looked at.
  - Now put there too when she is near: 0x000fe107, a tank (2.70 m),
    0x000ffb89, a tank (2.61 m), 0x00137ccb, a jeep (1.57 m), and 0x00125312,
    a tank (1.4 to 2.0 m).
  - Still waiting, being over 6 m up: 0x000f99ef (7.63 m) and 0x0011dab3
    (8.44 m), both armoured cars, and 0x0013cfd0, an attack helicopter with
    its pilot (47.77 m).
- The island's own parked vehicles (`fetch_world_vehicles`) still wait for a
  floor with no end.
