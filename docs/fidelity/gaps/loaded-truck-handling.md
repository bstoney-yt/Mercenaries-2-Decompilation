# A loaded truck felt the whole of its goods (behavioural discrepancy, P2)

Refs issue 1643. Reported from play 2026-12-17: a truck carrying cargo has the
wrong suspension and handling. Placement (issue 1642) and what a hard crash does
to the goods (issue 1644, [GAPS.md](../GAPS.md) P10) are separate.

**Found and changed:** on the original a truck feels goods on its bed at less
than their mass. Ours felt all of it. Whether that is all of what was reported
is open: the truck and load in the report are not known, and no loaded truck
has been measured in Xenia.

## Original

| What | Source | Level |
|---|---|---|
| Goods are bodies of their own, added asleep where they were authored | Xenia p769a; 0x82165958 | Measured; recovered code |
| A car's contact with any loose body, unless that body's owner is a car, gets a mass changer: 1 on the car's side, 2 on the other's | 0x8219B038, 0x8219B1F8 | Recovered code |
| If the loose body is a fake physics prop, the changer is instead `min(1, 0.02 x car / prop)` on the car's side and 1 on the prop's. It is put on even when it comes to 1, and replaces the car's own whichever came first | 0x82163308, 0x821620F0 | Recovered code |
| A factor scales that body's inverse mass, so a real good is felt at half its mass, and a fake one at its own up to a fiftieth of the car's | the fake rule only makes sense so; the solver's own reading of it was not traced | Inferred |
| A car's own collision, its bed with it, has no friction while it is upright | 0x8219ECA4; Xenia cargo4 | Recovered code; measured |
| Springs, engine, brakes and steering work from the car's own body and record. No use of its goods is noted in the car step | [vehicle-physics.md](../vehicle-physics.md), 0x8219EBF0 | Not found, which is not proof there is none |

So goods act on a truck only by pressing on it. That loads the springs, tips it
towards the load, and gives it more to pull away, stop and turn. The mapped
notes list no separate rule for a loaded truck.

## Ours, before

Port of the car's changer: `change_masses_at_cars` (`physics.rs`), after the
solve. It never reached goods on a bed. A bed is a triangle mesh, and Rapier
merges a mesh's contacts before it solves them, so the pushes it read from
`manifolds` were all 0. The truck felt every kilogram:

- real goods at twice what the original has;
- a heavy fake prop at its whole mass, not a fiftieth of the truck's;
- light fake props (PirCon002's crates, 6 kg on 2,600 kg) at their own mass,
  which is right, and is unchanged.

## Ours, now

`lighten_goods` (`physics.rs`) gives the truck back, before each step, the share
of each contact's last push that it should not have felt (`goods_felt`), at the
contact. **Invented** as a method, as Rapier has no mass scale for one contact:
exact at rest and under a steady pull, a step late in a knock. The goods are
pushed as before, so what throws them is not changed directly; the truck under
them does move differently.

The test car (1,400 kg), six real 100 kg crates behind its middle:

| | Empty | Loaded, before | Loaded, now | Half the load, all felt |
|---|---|---|---|---|
| Springs hold, more than empty, kg | 0 | 592 | 284 | 300 |
| Nose up, degrees | 0.19 | 1.58 | 0.84 | 0.88 |
| Origin above the ground, cm | 8.1 | 5.6 | 6.9 | 6.9 |
| Braking, 10 to 1 m/s, m | 17.9 | 23.1 | 19.8 | 19.7 |
| Turned in 1 s of full lock, degrees | 62.6 | 67.7 | 65.5 | 65.0 |
| Speed after 2 s, m/s | 12.93 | 12.99 | 12.90 | 12.89 |

These are the port's figures, not the original's.

**Crashes** (issue 1644): no throw was added or changed. The figures in GAPS P10
came from the truck as it was, so they moved a little. The same 29 runs of
`loaded_truck_crash_speed_sweep`: under 15 m/s all six crates stay, as before;
at 15 m/s and over all six stay in 10 of 24 runs (P10 has 12), 42 crates leave
(37), 28 of them through a wall (29) and 14 over one (8).

## Verification

`m2-engine`: `a_truck_feels_its_goods_as_the_mass_changer_has_them`,
`a_loaded_truck_handles_by_half_its_real_goods_mass`,
`an_empty_truck_and_light_fake_goods_are_felt_as_they_are` (an empty truck
gives the same figures to the last bit with the changer on and off).

**Log:** `cargo: ... weighs ... kg (real prop), the vehicle feels ... kg`, for
each good as it is loaded.

**To settle it in Xenia:** a parked truck, empty and then with goods of known
mass (OilCon020's El Grande), awake. Read each wheel's spring length (wheel
+0x08 times +0xF0). By its strength, the extra squeeze gives the mass felt: half
the goods', all of it, or neither. Then the same truck's braking distance from
one speed, empty and loaded.

**Play check:** drive the same truck empty and loaded; brake, turn and take a
kerb. Keep the `cargo:` lines. If a truck whose goods are all light fake props
feels wrong, this change is not the cause of it, nor its cure.

## Not covered

- Which goods of which contract are real or fake: the game's data was not at
  hand. The log line tells.
- A tank, boat or helicopter with a bed: the car's changer is the car's own, so
  real goods there are felt whole, as before.
- Friction between goods and the bed of a tipped truck is still at full mass.
- `change_masses_at_cars` also reads `manifolds`, so it likely misses other loose
  bodies whose contacts Rapier merges (meshes, compounds) when a car hits them.
  Left alone: it is not about cargo, and an empty truck must drive as before.
