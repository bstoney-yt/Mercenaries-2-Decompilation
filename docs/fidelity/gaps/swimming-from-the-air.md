# Swimming from the air

Behavioral discrepancy, seen in the bot runs of 2026-12-30 (ChiCon002) and
2027-01-01 (ChiCon003): put out of a sunk car in mid water, or after a jump
into deep water, she fell through the water to the bed and took the whole
drop as a fall. The port let the water take her only out of a jump.

## The original

- **Recovered code.** The in-air state (0x82171270) makes the same depth test
  as the on-ground one (0x82171330): the water at least half her standing
  capsule over her feet. If so it goes to swimming (Havok state 5), else it
  falls on. It looks for a wanted jump first.
- **Recovered code.** The in-air state does nothing at all while the first
  byte of the block its input points at (+0xB0) is set. That block is the
  person's +0x234: the half height is stored at +0x23C (0x821778F4), its +8.
  0x8217C4A8 fills the byte each step from the person's +0x2F4. The person's
  grapple begins at +0x2F0 (0x8217847C hands it to `Grapple_Release`), so the
  byte is the grapple's +4. `Grapple_Snapshot` sets it while the rope's
  constraint exists (0x82174238) and `Grapple_Release` clears it (0x82172990).
  So it holds off the water while she hangs on her grapple. It is no hold at
  take-off. With it set the ground state goes to the air, not to swimming.
- **Recovered code.** The hold at take-off is another byte, +0x250: a velocity
  set outright (0x82179ED0) runs one step without the state machine
  (0x8217A2D0).

## The port

`Player::water_takes` (`player.rs`) lets the water take her on her feet and in
the air, once the held step is over and a jump has reached the in-air state.

As she starts to swim, out of the air or from the ground alike (wading in),
her stance and action are set back to `Upright` `Idle` and a jump's rise is
dropped, so that no action left over holds her still in the water.

- **Inferred**: that her action ends there. The animation tables have a `Swim`
  stance entered from any handle (recovered data), but the change of state in
  the 360's program is not traced: 0x8217C4A8 sets only that she swims, and no
  stance or action.
- **Invented**: `Upright` `Idle` as the state she swims in. The port does not
  keep a `Swim` stance, and this stands in for it.

## Left as it was

- **The fall down to the water.** In the original 0x8217C4A8 ends the fall as
  swimming begins and sends its distance, from where she left the ground to
  where the water took her (0x8217C410, recovered code), unless the person's
  +0x3D8 or +0x224 is set. 0x82205F20 makes damage of it, but skips a player
  whose record has 1 or 2 at +0x40. What sets +0x3D8, and what +0x40 is, is
  **Unknown**. So by the code read, a dive from 5 m or more over the water may
  cost her health in the original. In the port it costs nothing: **invented**,
  as it was for a walk off an edge. A recording of a dive from 6 m and one from
  16 m would settle it.
- **Take-off and landing.** The original's ground state makes the depth test in
  those too, since they are only the animation's. The port waits for their
  clips to end.
- **On the grapple.** The flag above is not ported. The swim update still runs
  while the port's line reels her in (`grapple.rs`), so low over deep water
  she may start to swim on the line, where the original's flag prevents it.
  Possible before for a hook fired from the ground; now in a jump too.

## Checks

- Tests: `put_out_of_a_vehicle_in_mid_water_she_swims_and_never_reaches_the_bed`,
  `a_jump_from_a_quay_into_deep_water_ends_in_a_swim`,
  `a_fall_onto_ground_or_into_shallow_water_still_lands_and_hurts`,
  `water_takes_her_in_the_air_but_not_in_a_take_off_or_a_held_step`.
- `the_whole_check_passes_on_a_made_up_pier` runs the in-game check below on a
  made up pier. Without the fix it fails in both parts.
- In the game: `--air-swim-check` with `--spawn -657,125`. Its first version
  was played with the game files: put out in mid water she swam after 2.63 s
  and lost half her health without the change, and swam after 0.07 s unhurt
  with it. Its jump was not judged in either run: the swim of the first part
  was still on when she was set down for the second (`Player::drop_at` keeps
  one, and she does nothing until she has landed), 4 m under a pier's deck at its side.
  The check now stands her on the deck, dry, before each part. **Not played**
  in this form yet.
- Not compared with a recording of the original: no comparison scene shows
  water.

## Where to jump

A pier runs out to sea along x -671 to -644, z 81 to 177. From (-657, 125)
run west, towards (-680, 125), and jump where the deck ends, 14 m on.

- **Recovered data** (the 360's placed layers, terrain, water heights and the
  collision of the pier's two models, d2fb62de and 1d20e058): the deck is at
  -18.6, and -18.4 along its side; the sea at -36.0, with no inland water; the
  bed at -71 past the edge. So it is 17.5 m down into 35 m of water. The
  pier has rails on both sides at z 82 to 105 and 154 to 177 and none
  between, and no model is placed on its deck between z 102 and 147.
- **Inferred**: that the pier is there in free roam in the PC's files too, from
  the played check, which set her down at -22.5 where the ground is at -33.8.
- From so high the original may hurt her (above): this spot shows that she
  swims, and is no evidence for the port's free dive.
