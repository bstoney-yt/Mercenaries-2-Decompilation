# White leaves in the trees, and flickering wreck smoke (playtest items 39, 42)

P2, visual. Corrected 2026-12-31, open until played: that these faults are
what the playtest saw is Inferred, no picture of the game was compared.
Evidence levels are those of the [README](../README.md).

## 1. White patches in the leaves

**Original.** Recovered code unless marked:

- The material loader 0x8256DD60 keeps the model file's flag 0x0080 as bit 8
  of the material and 0x0200 as bit 10.
- The models' colour lists (0x821C98D0, 0x821CADD8, 0x821CBC90, 0x821C9BF0)
  and depth lists (0x821CA040, 0x821CB5F8) leave out a material with bit 10.
- Their shadow lists (0x821C9CD8, 0x821CB1C8, 0x821CBD88) take only a
  material with bit 8, and put it in draw list 0. That this is the shadow
  list: the terrain's own routine for the same slot of its class, 0x821F56C8,
  names itself `TerrainMeshRenderable::RenderShadow` and fills list 0, and
  the next slot's, 0x821F5990, `RenderZPass`, fills list 1. That a slot means
  the same in both classes is Inferred; what empties list 0 was not traced.
- Recovered data (360 `vz.wad`, 16,161 materials of 3,007 models): 42
  materials of 39 models have 0x0200. 40 have 0x0080 too and only cast: the
  white leaf sheet of two crowns (texture `b3ca7f5a`), a dark blob on the
  trees (`ec8f5845`; both described by the study of the playtest), and others. Two (models `3a1b2723`, `abfc92ee`)
  lack 0x0080 and are drawn nowhere. None is of a merged town block.
- Not settled: the renderer of combined meshes (0x821EBFF0) has no such test
  in its draw. Whether one of the 39 models ever reaches it is Unknown.

**Ours, before.** `flags` in `crates/m2-engine/src/model.rs` had neither, so
these stand-ins were drawn in colour among the real leaves.

**Now.** One with both flags is drawn into the shadow maps alone
(`MaterialDesc::shadow_only`); one with 0x0200 alone is left out. Shadows of
the 40 are as they were, and no distance changed.

**Still different.** The port has every lit solid or cut-out surface cast.
The original has only those with 0x0080 cast, so a tree's real leaves of
flags 0x0418 cast here and not there: its shadow may be denser. Not changed:
1,656 of the drawn materials lack the flag, and what that does to the island's shadows
needs a look at pictures.

## 2. Wreck smoke and flames flicker

**Original.** Recovered code unless marked:

- 0x821E3440 takes each particle's depth along the camera's forward and
  sorts them all by it (0x821E4238, 0x821E4450).
- A keyed setting holds its last value past its last key (`EffectKey_Eval`
  0x821DF920). An effect's rate is read at the effect's own age
  (0x821DBE70), which nothing sets back.
- A part's state starts its effect once (`Effect_StartOnHardpoint`
  0x8222FA68). A vehicle's spray is put back when it is found gone, else only
  turned up and down (0x82257B70).
- Recovered data: `global_particle_firemediumsmoke_smoke_vehicle` has four
  keyed emitters. Two start at 31 and 60 particles a second and are at 3.67
  from the second frame (1/30 s) on.

**Ours, before.** The sprites were sorted by distance to the eye and cut into
runs of smoke and of glow, which the draw queue sorted again by depth. Off the
middle of the view the two differ, so runs changed places as the camera
turned. And a held effect's rate started over at its last key (invented): the
wreck's first puff every 1/30 s.

**Now.** Both sorts go by the depth along the view, and a held effect's rate
runs once.

**Held effects whose rate ends at 0.** They exist, and holding the last value
ends them. Of the effects the port holds, 15 templates have one, none with
any other emitter that goes on, all with `AutoDelete`:

- 14 are started by vehicles' part states (a blast; damage smoke that thins
  out after 8.5 s). The original starts these once, so they end there too.
- One (`4720a979`, `Duration` 10 s) is a vehicle's splash in the water. The
  original puts it back once it has deleted itself, so the port now does
  (`Particles::renew`); before, it came every 1.7 s.

The template of a round in flight was not surveyed. The original makes a
round's effects with the round, once.

**Still different.** A held effect with `AutoDelete` ends in the original
after its `Duration` (3 s for that damage smoke); in the port it goes on until
its rate ends or its source stops asking.

## 3. Not compared

No run, picture or video of the original, and none of ours: the game's PC
files are not on the machine this was made on. The pictures looked at are
those of the tests' made-up scenes.

## 4. Play check

Large canopy trees on a hillside: no white or dark flat cards in the crown,
and a shadow still under it. Then destroy a vehicle and turn the camera
slowly with its smoke and flames near the edge of the picture: steady, and
probably thinner smoke than before. Drive a car through shallow water.

## 5. Tests (made-up data)

`a_stand_in_that_only_casts_is_kept_out_of_the_colour_picture`,
`a_shadow_only_surface_casts_and_is_not_seen` (GPU),
`smoke_and_glow_keep_their_order_as_the_camera_turns`,
`a_flame_off_the_axis_shows_over_the_smoke_behind_it` (GPU),
`a_held_effects_rate_runs_once_and_holds_its_last_value`,
`a_held_burst_comes_again_only_from_a_source_that_renews_it`,
`a_held_splash_is_put_back_when_its_time_is_up_and_a_parts_smoke_is_not`.
