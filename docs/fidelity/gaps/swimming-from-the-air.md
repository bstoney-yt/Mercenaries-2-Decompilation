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
As she starts to swim her jump's action ends, so it cannot hold her still.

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
- In the game: `--air-swim-check` with `--spawn -671,153`. Not run yet.
- Not compared with a recording of the original: no comparison scene shows
  water.
