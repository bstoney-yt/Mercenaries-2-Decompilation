# Points ahead of the camera: the height is over the ground or sea there

Functional bug. Added 2026-12-28; it takes over from draft PR 1677. For this
subject it replaces what [GAPS.md](../GAPS.md) says of "Points ahead of the
camera". Not yet played.

The scripts ask for such points by `Pg.FindPointFromCamera` (0x823374C0) and
`Pg.SpawnFromCamera` (0x82336E58): where support helicopters, planes and
supply drops start.

## The height

- **Original (recovered code, read again 2026-12-28):** both natives take the
  terrain's height at the point (0x82194E20), then ask for the water
  (`Water_HeightAt`, 0x821D15A0) from that height. The higher of the two,
  plus the height the script gave, is the point's. The player's own height is
  not used.
- **Original (recovered data, the support scripts):** the helicopter that brings
  soldiers starts 150 m from the camera and 50 m up (250 m with a second player,
  `MrxSupport.GetSpawnHeight`), or 50 m over the smoke if that is higher.
- **Ours, before (Invented):** the height was over her feet. With a hill more
  than 50 m over her at the point, a helicopter started inside it.
- **Ours, now:** the same rule as the original, from a snapshot of the terrain
  and water the game feeds the scripts each frame
  (`crates/m2-engine/src/physics/ground_snapshot.rs`; `ahead_of_camera` in
  `crates/m2-game/src/api.rs`). Not checked against an emulator.
- `Water_HeightAt` refuses a point more than 0.80 m over the water's level.
  Ours does not test that: such ground is higher than the water anyway, so the
  answer is the same.

## Where ours differs, and open

- **Not ported:** the radius of `FindPointFromCamera` and `SpawnFromCamera`'s
  flags, by which the 360 lifts the point clear of what stands there
  (0x82336528). So over a roof, a bridge or a pier the point is taken from the
  ground or water under it.
- **Not ported:** the moving surface's height (0x821D2F80), which these two
  callers have added to the water's.
- **Invented:** a cell that is not loaded. The 360 then tries the cells beside
  the nearest edges, and with no answer takes a terrain height of 0
  (0x82194E20, recovered code). Ours takes her feet and says so in the log:
  while no terrain is loaded, where the point's 400 m cell is not loaded, and
  where there is neither terrain nor water. This includes sea whose cell is
  not in. Whether the 360 ever asks over such a cell is Unknown.
- **Invented:** past the last cell ours takes the water alone, where the 360
  has a terrain height of 0.

## A helicopter that lands where it starts

Seen in the bot's GurCon052 logs of 2026-12-28 (as reported; the logs were not
read for this note): two troop helicopters counted as landed where they
appeared, on a ridge about 120 m from the flag.

- **Ours:** once `HeliPilot::land_near` (`crates/m2-engine/src/heli_pilot.rs`)
  has a landing spot, a helicopter that has stood on something for over 0.5 s
  counts as landed, however far off the spot it is.
- **Original (recovered code):** the landing task (0x822AF3D8) does the same.
  It looks at the distance to the spot, and in both cases a helicopter that is
  not airborne ends the task as done. So this rule was **left unchanged**: the
  fault was the start, not the landing.
- **Not ported:** the 360's planner allows the landing task only for a
  helicopter that is airborne, and `HeliTakeoff` (0x822AF2F8) makes one so
  ([ai-planner.md](../ai-planner.md)). A helicopter already standing when the
  order is planned would then take off first (**Inferred**). The soldiers'
  script gives the order from the event that the helicopter woke, most likely
  before it has stood for 0.5 s (**Inferred**), so whether that ever happens to
  a delivery is **Unknown**. Ours never takes off before an inbound landing. To
  settle it, watch in the original a delivery that starts on the ground.

## Tests

`crates/m2-game/src/ground_tests.rs` (`a_delivery_over_a_hill_starts_above_the_ground_there`
fails with the old height), `ground_snapshot.rs`, and
`a_cell_not_yet_in_is_known_as_land_to_come` in `stream.rs`.

## Play check

Call soldiers at an outpost facing a hill, and again with the hill behind.
The helicopter should appear above the hill and fly to the smoke before
anyone gets out. The log should not say `lands (Landed)` far from the flag. If
it says `the terrain cell is not loaded for the point ahead of the camera`,
that start was still taken over her feet.
