# New vehicles popped in

Added 2026-12-31, from playtest item 16: traffic appeared all at once.
Class: Missing behaviour. Priority: P2. Fixed, **not yet played**. The
original's rules, with their addresses, are in
[road-routes.md](../road-routes.md#the-fade-in-recovered-code) (which spawns
fade and the curve) and [lod.md](../lod.md) (how a part-faded model is
drawn). Evidence: **Recovered code**, unless marked.

## What changed

- **Who fades.** Road traffic (`roads.rs`), the live vehicle spawners
  (`traffic.rs`) and the scripts' helicopter waves (`mission.rs`) ask for it.
  Not the layers' own vehicles, the patrol boats among them, the pursuit's,
  or the scripts' other spawns: the original does not fade those either.
- **The curve** (`m2-engine` `spawn_fade.rs`, 0x82261F28): the vehicle comes
  up evenly over 0.75 s; its riders are not drawn until it is past one half,
  then at the square of its opacity. It is whole at once when she boards it.
  It comes up again each time its model is made on waking (**Inferred**).
- **The drawing** (`m2-render`, 0x821C4498, 0x8256BBA8): a solid or cut-out
  draw with an opacity under one lays its depth first, with no colour, and
  its colour is then blended over what is behind it on display values. Its
  inside does not show through. Its shadow is whole from the start, a
  rider's too while they are not drawn yet (**Inferred**: the two draw slots
  taken for the shadow and depth passes do not read the opacity).

Where, when and how far off vehicles appear is unchanged.

## Not as the original, or not known

- **Its time starts** when its model is up and it stands in the world; the
  360's when its model is made. The port's model and place come apart.
- **All fading depth is laid at once**, before the first fading draw; the
  360 lays each segment's just before its colour. Of two fading vehicles that
  overlap, the nearer hides the farther. **Approximated.**
- **Glass** and other see-through parts are blended as ever, their alpha
  times the opacity, with no depth laid. **Approximated.**
- **Mounted weapons**, the exhaust's haze and thrown-off parts are whole
  from the start. For what hangs on a vehicle other than by a seat this is
  the original's (only seat links get the value, 0x82261CE8, and children are
  made without the flag, 0x82408C30).
- **With 128 fading at once** the 360 leaves the next at opacity 0; here it
  comes up whole. Not reproduced on purpose.

## Left for others

- **People from the spawners** fade in in the 360 too (0x82243CA0 asks for
  each it sends). Not done: this item is the vehicles.
- **The blob shadow** under a vehicle: main draws none yet. Once it does, its
  darkness is to be multiplied by p⁴ while the vehicle comes up (0x82261F28).
- 0x8244C2B8 asks for the fade as well; what it makes is not traced.

## Tests

- `m2-engine`: `spawn_fade` (the curve, waiting, boarding, waking, who asked),
  `a_fading_models_solid_pieces_are_drawn_over_the_world`.
- `m2-render` (GPU): `a_fading_solid_shows_what_is_behind_it_and_not_its_inside`,
  `a_fading_cut_out_keeps_its_holes`, `a_fading_solid_casts_its_whole_shadow`,
  `a_solid_faded_away_altogether_hides_nothing`.
- `m2-alpha`: `a_vehicle_sent_comes_up_with_its_riders_and_a_layers_stands_whole`,
  `each_vehicle_put_on_the_roads_comes_up`,
  `a_live_spawners_vehicle_comes_up_and_a_layers_boat_stands_whole`,
  `a_waves_helicopter_comes_up_and_the_scripts_own_stands_whole`.
- `--spawn-fade-check` with `--mission`: a street of Maracaibo's centre. Needs
  the game's files; not run yet.
