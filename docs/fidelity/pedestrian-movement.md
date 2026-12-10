# Passers-by on the move: sidewalk routes, the path follower and stepping round others

[civilians.md](civilians.md) maps the pedestrian brain (`AIPed`): who gets
one, its states, and what makes it panic. This page maps how a passer-by
actually walks: how a sidewalk route is built, how the path follower
steers along it (looking ahead, slowing in turns, turning its head), how
it steps round other people, cars and props, and when it moves on to the
next point. It also cites the brain's state steps that were named before
but never cited.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `ped-2026-12-02`; the `AIPed_*` names are older).

Why this system: after [runtime-managers.md](runtime-managers.md), the
biggest uncited gameplay block was 0x822FB000-0x82304200 (90 uncited
functions): the pedestrian brain's internals.

## Summary

- Traced: a sidewalk route (`Sidewalk_BuildRoute` 0x82300078) is up to
  **63 points** along the walker's sidewalk path, at one random offset
  across the walkway (a quarter to three quarters of the way across), a
  point every **5 m** (10 m when re-planned on the move).
- Traced: the path follower (`PathFollower_Step` 0x822FE6E8) heads for a
  point **3 m ahead** along the route, turns the head there, and slows
  to as little as **0.7** of its speed in a turn.
- Traced: every 1 to 2 s it looks for people, vehicles and props within
  **7 m** of a point 5 m ahead (`PathFollower_RefreshNeighbours`
  0x822FF0C8); any that would pass within 1 m in the next 4 s push it
  sideways and slow it, and set off a bump remark.
- Traced: it moves on to the next point within **1 m** of it (0.2 m at
  the last one), or once it has passed it within 3 m; at the end the route
  is cleared and the brain plans again.

## Building a sidewalk route (`Sidewalk_BuildRoute`, 0x82300078)

Traced:

1. The walker's sidewalk record (store 0x836541E8) names a path object;
   its path resource (kind 0xBCFE6314) must be loaded and of model kind 2
   or 4.
2. The path's cross-section at the walker (0x8223E508 with the path's
   0x836542FC record) gives the walkway's inner and outer edges for the
   record's lane (its signed byte +0xC: the sign is the side, the size the
   lane). One offset across it is picked: 0.25 + random × 0.5 of the way
   from inner to outer, negated on the left side. A negative stored
   fraction means "pick one now".
3. Point 0 is where the walker stands. If the walker's place on the path
   is one of its ends (0 or 1) and this is not a re-plan, point 1 is the
   walker's place moved onto the offset line.
4. Then, from the walker's place along the path (its parameter at +4),
   a point every `5 ÷ path length` of the path (10 on a re-plan) in the
   record's direction (byte +0xE: forwards above 0, else backwards),
   until the parameter passes the end; each point is the path's point
   there moved sideways by the offset, square to the path. On a re-plan
   the offset is picked afresh for each point.
5. At most 63 points; the route is copied into the follower
   (`PathFollower_SetRoute` 0x822FF2F8) and its index reset to 0.

## Following it (`PathFollower_Step`, 0x822FE6E8)

Traced, each step:

- **Aim point.** With a route of two points or more and the follower
  running, the aim is the point 3 m further along the route from where
  the walker's projection on the current leg is
  (`PathFollower_LookAhead` 0x822FDF58); else the current point.
- **Head look.** With more than two points, the `HeadLook` state is given
  the aim point and a time 0.5 s from now.
- **Turn slow-down.** The cosine between the way to the current point
  and the way to the aim point, but not under 0.7, scales the speed.
- **Neighbours** (only while walking, mode 3). Every 1 + random s
  (`PathFollower_RefreshNeighbours`) the list is rebuilt from three kinds
  of object (0x82151F08, 0x8218EB20, 0x821887A8; Inferred: people,
  vehicles, props; each added by `PathFollower_GatherNear` 0x82304AB0) within 7 m (squared 49) of the point 5 m ahead, with
  the walker's own radius from its 0x83651CAC record. For each one that
  is ahead and moving its way:
  - if the walker's next 2 m pass within 0.5 m of it (squared 0.25),
    the speed is scaled by the distance to it × 0.25, kept between 0.5
    and 1;
  - if their closest approach is within the next 4 s and within 1 m
    over the ground, it adds a sideways push square to the line between
    them, weighted 1 − 0.1 × distance (kept 0..1), turned round if it
    points the wrong way;
  - if that approach is also within 0.25 s and closer than the sum of
    their radii, it sets off a bump remark (0x438C974D, or 0x253CFD09
    when the walker's current point has flag bit 1; reach 50 m, through
    0x82253960).
  - The pushes are averaged; the walker's avoidance vector eases towards
    the average at rate 4 per second (1 per second back to zero when
    there is none).
- **Move.** The way to go is the aim direction plus 0.85 × the avoidance
  vector, normalised. The speed is the walker's speed (+0x70; 0.67 when
  the current point has flag bit 1) × the turn slow-down × the neighbour
  slow-down. The step posts a velocity request (kind 1) and, when the way
  has any ground component (squared over 0.01), a facing request (kind 2)
  to the move bus 0x83238F90.
- **Next point.** Within 1 m of the current point (0.2 m at the last
  one), or within 3 m and past it along the leg, it moves on; past the
  last point the route is emptied.

## Other state steps now cited

From the brain in [civilians.md](civilians.md); Traced as named there:
`AIPed_Cower_Step` 0x82300AC8 (plays the panic set's cower clip),
`AIPed_FakeDead_Step` 0x82301AE0 (plays clip 0x9C9F3F13 and checks
0x822FDDD0; Open: the exact get-up rule), `AIPed_LivingWorldObject_Enter`
0x82302240, `_Exit` 0x823022E8 and `_Step` 0x82302398 (Inferred: go to
and face the object's use point), `AIPed_GoThere_Step` 0x823025B0,
`AIPed_WatchPanic_Exit` 0x82302910, `AIPed_JustWalk_Step` 0x82302C48
(remarks through `AIPed_Remark`), `AIPed_StopAndChat_Exit` 0x82302FC0 and
`_Step` 0x82303030 (the chat timings in civilians.md),
`AIPed_StopAndIdle_Enter` 0x82303510 (idle clip 0xCD9B7E20) and
`AIPed_Sidewalks_Enter` 0x82303840 (builds the first route with
`Sidewalk_BuildRoute`).

Helpers: `AiObj_Position` 0x822FD948, `AiObj_Forward` 0x822FD9C8,
`AiObj_Velocity` 0x822FDA48 (the physics body's velocity),
`AiState_FindByName` 0x822FDBE8, `AiState_FindLivingWorldObject`
0x822FDB70. The rest of the block (0x822FB228-0x822FD8D0) is the brain's
generic state-tree code: state records, child lists, name hashes and
destructors (Inferred from their shape; not named one by one).

## The port today

The port's passers-by (`npc.rs`) have no sidewalk route builder or path
follower of this kind (checked: no sidewalk route code in `npc.rs`,
`population.rs` or `roads.rs`); their walking is the port's own.

## Port checklist

1. Build sidewalk routes as above: up to 63 points, 5 m apart (10 m on a
   re-plan), at a random 0.25-0.75 offset across the walkway, on the
   record's side and direction.
2. Path follower: aim 3 m ahead along the route; head look at the aim
   point; speed × max(0.7, turn cosine).
3. Neighbours every 1-2 s within 7 m of a point 5 m ahead; the 4 s / 1 m
   closest-approach push (weight 1 − 0.1 × distance), averaged and eased
   at 4 per second; the 0.5 m slow-down band (0.5 to 1).
4. Steering = aim + 0.85 × avoidance; speed × 0.67 on flagged points.
5. Advance within 1 m (0.2 m last) or past the point within 3 m; re-plan
   at the end.
6. Bump remarks 0x438C974D / 0x253CFD09 through the chatter system
   (50 m).

## Measurement

Coverage: 11 functions named and 12 older names cited; with the other
functions this page cites, 29 new (6,018 to 6,047 of 38,832 functions,
15.5% to 15.6%).

For the port, a unit test can pin the route builder: a straight 50 m path
walked from its start gives 11 or 12 points 5 m apart, all at the same
offset between a quarter and three quarters across.

## Still open

- The three neighbour sources (0x82151F08, 0x8218EB20, 0x821887A8).
- The names of remarks 0x438C974D and 0x253CFD09 (0x438C974D is also the
  2 m remark in [civilians.md](civilians.md)).
- What sets bit 1 of a route point's flags.
- The cross-section routine 0x8223E508's edges, beyond inner and outer.
