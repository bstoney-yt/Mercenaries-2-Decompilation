# Water in places below the sea's level (#1751)

Rendering/movement · P2. Seen in play on 2026-12-24: an underpass in
Maracaibo was full of water, and the player character swam at
(2678.5, -41.6, 890.5), 5.6 m under the sea's level of -36.0, with the
streets around at about -34. Changed in code; **not shown to dry that
underpass**, because the grid's points there have not been read.

1. **Original**: the water's level at a point comes off the game's water
   heights (`watr`, type 0x4D7D30C4), between the four grid points round it
   (0x821D28D8, called by `Water_HeightAt` 0x821D15A0 and
   `Water_SampleHeight` 0x821D1498; recovered code, as recorded in
   `crates/m2-alpha/src/game.rs` `box_under_water` and
   [flight.md](../flight.md)). It was not read again for this change. The
   grid is 257 x 257 points, 32 m apart; 38,078 have water and 27,971 read
   -50 with their mask byte 0: no water. Open sea reads -36, and so does land
   the sea lies under (recovered data, `crates/m2-assets/src/water.rs`).
2. **Ours, before**: `Physics::water_at` took the higher of the grid and one
   sea level that held everywhere, and the sea was drawn as one plane
   following the camera, so the grid's dry points had no effect. Any open
   ground below -36 was flooded.
3. **Difference**: water drawn, swum in and driven into where the data has
   none.
4. **Correction**: `Physics::sea_at` gives no sea in a cell whose four points
   are all dry (`WaterHeights::cell_dry`). Swimmers, boats, sinking vehicles,
   rounds hitting the water, helicopters' heights and landing searches read
   it, and `sea_with_gaps` (`crates/m2-engine/src/stream.rs`) leaves the same
   cells out of the drawn sea. Unchanged: cells with any wet point, rivers
   and pools, the sea past the grid, and everything where the heights can't
   be read. A boat asks at every point its floats sample (`float_water`,
   `crates/m2-engine/src/physics.rs`), not once at its middle, as
   `Boat_HighestWaterOnGrid` (0x82199D40) probes the water at each point of
   each float's grid (recovered code, as recorded in flight.md): over the
   edge of a dry cell only the floats that reach the sea hold it up.
5. **Inferred**: that a cell is dry only when all four points are. In a cell
   with both, the 360's level runs between them, down towards -50; how it
   treats the dry points there is not recorded, so the sea keeps its level
   over the whole cell, and its edge is the cell's.
6. **Verification**: tests `the_sea_is_only_where_the_water_heights_have_water`,
   `a_boat_floats_where_the_water_heights_have_the_sea`,
   `a_boat_over_the_edge_of_a_dry_cell_floats_at_its_sea_end_only`,
   `a_floats_grid_reads_the_sea_at_each_of_its_points`,
   `the_sea_is_drawn_once_everywhere_but_in_the_dry_cells`,
   `below_the_seas_level_she_swims_only_where_the_heights_have_water`.
7. **Risk**: if the grid calls a cell dry that holds visible sea (a narrow
   dock, say), that water goes. The grid's own word is followed.

## Still missing

- **The points at the underpass.** It lies in cell (211, 155), between x 2656
  and 2688 and z 864 and 896. If any of its four points reads -36, it stays
  flooded. With the game installed:
  `cargo run --release -p m2-engine --example waterfit -- "<install dir>" 2678.5,890.5`
  prints them, and so does the `water:` log line in play.
- **The finer mask.** 132,094 bytes after the grid's own mask are not decoded.
  That is 4 short of 1028 x 1028 bits (four 8 m squares a cell each way),
  arithmetic only. If it bounds the water more closely than 32 m, it is what
  would settle a cell with both kinds of point.
- **How the 360 draws the sea's extent** (`WaterSurf_AddPatch` 0x821D16F8,
  `WaterSurf_BuildGrid` 0x821D3438, the `WaterClip` texture) is not traced.
- The minimap still colours ground below -36 as water
  (`crates/m2-assets/src/minimap.rs` `radar_map`), and the route planner for
  boats still goes by the one level.

## Log lines

- `sea: at -36.0, left out of the N of 65536 cells the water heights call dry`
  at the world's load; or that no heights were read, or no cell is dry.
- `water: at [x, y, z] decided by ...` as she starts to swim, with the cell
  and its four points.
- `water: none at [x, y, z], N m under the sea's level: ...` as she goes under
  the sea's level on dry ground.
