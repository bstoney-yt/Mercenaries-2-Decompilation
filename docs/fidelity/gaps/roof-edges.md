# Walking off a roof, and getting out of a vehicle past its edge

Two functional bugs, found 2027-01-01 by reading both codes. Changed; not yet
played. Evidence levels are those of [the README](../README.md). Nothing was
watched in the original.

## Soldiers ran off the roof they were set down on

In the bot's log a helicopter set loads down on roofs in PirCon051, GurCon052
and AllCon053 (x -1349, y -26, z 183). Sent for the outpost's flag, they ran
off the edge.

**Original (recovered code).**

- People's path search won't leave the body underfoot where the floor falls
  more than 2 m (0x822E46B0, 0x822E4358; the 2 at 0x820F8C50). With no way
  found they still head for the goal (0x822BF1C0, 0x822D19C8).
- The steering then makes the same test itself (0x822C38C8, 0x822C2908): from
  where they are to where 3 s at the wanted speed would take them (1.5 at
  0x820BB6AC times 2 at 0x820C77A4).
- Over a ledge the wanted speed is zero until the next test, 0.3 s on
  (0x820BAF0C), or until they head elsewhere: the unit heading dotted with the
  kept one is under 0.9 (0x820D3254). What is kept is 1.5 s of travel in
  metres, not a unit vector, so the angle that counts depends on the speed:
  about 84 degrees at 5.5 m/s.
- It is on while they hold no path, or something is in the way of the one
  they hold (0x822BE240).
- The walk back to a post is such a move too: a path is asked for and steered
  along (0x822B1BD0, 0x822BF7A8, 0x822B1900).

**Ours, now** (`crates/m2-alpha/src/npc.rs`, `EdgeWatch`, used by
`Npc::steer_to`): the same test, reach, limit and times, for whoever
`steer_to` moves with no way found or the search still on. The walk back to a
post goes through it.

**Different on purpose:**

- The original lets the one think that tests move, so someone stopped creeps
  on a little every 0.3 s. Whether that ever takes them over the edge is
  **unknown**. Ours stops at once and stays stopped.
- The original leaves the test out for the rest of a frame that has spent its
  time for minds (+0x7F0's 4, set in 0x822F8270). Ours always tests.
- Ours also tests again when somebody walking turns, not only once stopped.
- The port's own glide (invented: after 1.5 s no nearer, straight to the point
  through whatever is there) no longer starts with no way and a ledge on the
  straight line. The original has no such glide.

**Still different:**

- The original looks again for a way about every 4 s near where it found none
  (+0x3A8). Ours searches once for each goal.
- With a way held, ours doesn't test when something is in the way.
- These walks don't use `steer_to` and have no ledge test: a clear patrol leg
  (as in the original, which holds a path there), strolling, fleeing, the
  alarm run, boarding, walking to a thing to use, routes of several points,
  and the close-quarters moves and sprint in a fight. Following her has an
  invented stop of its own. They were not compared.
- Both look only where the line leaves the box of the body underfoot. A roof
  smaller than its building's box, or made of several bodies, can still be
  walked off. Terrain is no such body: cliffs don't stop anyone.

## She skipped the fall getting out past an edge

**Original (recovered code).** The exit (0x822A2648) asks whether the spot
where the clip left her is clear (0x8229A8D8: terrain over her, solid things
round her). Its look for what is under her is not asked for. Clear, she stays
there and her physics is set to that place (0x8225BAD0). That she then falls
is **inferred**.

**Ours, before.** `get_out_at` (`crates/m2-alpha/src/game.rs`) stood her on
whatever was up to 58 m below, at once.

**Ours, now.** With 3 m or more under her she falls from where the clip ends.
Under that she is put down as before. The 3 m is **approximated**: the original
has no height there, and the limit is the one `get_out` already used.

Open: whether anything on the player's use key keeps her from such an exit in
the original was not traced.

Soldiers set out in the air beside a roof were not changed. Where the
original's exit clip ends for a helicopter's rear seats has to be measured
first.

## Tests

`npc.rs`: `one_sent_off_a_roof_with_no_way_down_stays_on_it`,
`one_set_down_at_the_edge_does_not_step_off_it`,
`one_whose_way_is_still_looked_for_waits_at_the_edge`,
`one_stuck_on_a_roof_does_not_glide_off_it`,
`one_whose_post_is_below_the_roof_does_not_walk_off_to_it`; guards
`a_low_step_and_stairs_are_still_walked_down` and
`one_pushed_off_his_post_on_flat_ground_walks_back`.
`game.rs`: `out_by_her_clip_past_a_roofs_edge_she_falls_from_where_it_ends`;
guard `out_by_her_clip_on_flat_ground_she_stands_at_once`.

In the game: `--roof-edge-check` does both on a platform of its own. A soldier
who only stands there does not pass it: he must be able to walk, alive, still
sent and held before the ledge (`the_roof_edge_check_wants_the_ledge_to_hold_him`
in `main.rs` plays that part in a world made by hand).

## Play check (not done)

AllCon053, the roof at about x -1349, y -26, z 183 (8 to 9 m high).

1. Stand on the ground beside it, near x -1365, z 186 (worked out from the
   log; move if something is in the way). Throw the soldier delivery's smoke
   onto the roof.
2. Those who stand on the roof and are sent to the flag stay on it or take a
   way down. None runs off. The log has `stops at .. short of an edge` once
   for each stop.
3. One whose door is past the edge can still fall. That was not changed.
4. Land on the roof yourself with your door past the edge and get out. You
   fall from the door's height and land hard; you are not on the ground at
   once. The log has `where her clip ends, at .. : she falls`.
5. Get out on level ground: as before.
