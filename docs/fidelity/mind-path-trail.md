# A mind's path trail: nodes, spline and closest point

This page covers the uncited functions of 0x822E0000-0x822E7FFF of the
Xbox 360 program. Most of them keep a **trail of path nodes**: a linked
list of points a person moves along, drawn as a Hermite spline. The page
also covers:

- the list of the 16 percepts a person feels most strongly about, and a
  crowding factor drawn from it;
- a three-ray probe;
- a few small maps and helpers.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `pathspline-2026-12-02`). The authored paths' curve
(the same Hermite pieces) is in `m2-engine` `path_curve.rs`. Path
requests are in [ai-state-tree.md](ai-state-tree.md).

## Summary

- Traced: **trail nodes**. A node is a pooled record:
  - links: next (+0) and previous (+4);
  - position (+8), tangent (+0x14), chord to the next node (+0x24) and
    measured length (+0x28);
  - dirty flags (+0x2C), a corner flag (+0x44) and a reference count
    (+0x48).

  `PathNode_Alloc` 0x822E49D0 takes one from the pool (0x8313427C) with
  a count of 1. The pool's live and total counts are 0x83134274 and
  0x83134278. A node whose count falls to 0 goes back on the pool's free
  list (+0x118); see `PathNode_ReleaseChain` 0x822E6900 and
  `PathList_TrimFront` 0x822E5D28.
- Traced: **adding a point** (`PathList_Append` 0x822E4BF8). A point
  closer than **√0.3 ≈ 0.55 m** to the last node is not added.
  Otherwise it becomes the new tail, and it and the old tail are marked
  for a tangent refresh.
- Traced: **tangents** (`PathNode_RefreshTangent` 0x822E6248). A node's
  tangent is the unit sum of the unit direction from the previous node
  and the unit direction to the next.
  - When that sum's squared length is at most **0.2** (the path doubles
    back), the node is a **corner**. It keeps the outgoing direction,
    and the incoming piece uses the direction from the previous node
    (`PathNode_Tangent` 0x822E61A0).
  - The end nodes use their one leg.
  - The chord to the next node is kept.
- Traced: **piece length** (`PathNode_UpdateLength` 0x822E2258) is
  measured over **8 points** of the piece (0x821B3728, the same measure
  the authored curve uses) once the tangents are fresh.
- Traced: **a point on the trail** (`PathSpline_Eval` 0x822E6020). This
  is the Hermite blend of the piece's two nodes. Each tangent is scaled
  by the piece's measured length times **2 × (1 − k)**, where k is a
  value the caller passes (Inferred: a tension; k = 0.5 gives the plain
  length scale). It can also return the direction (`Hermite_Tangent`).
- Traced: **the closest point** (`PathSpline_ClosestT` 0x822E5878)
  finds the fraction along a piece nearest to a point, measured flat (x
  and z).
  - It starts from t = 0, 0.5 and 1 and narrows the three by fitting a
    parabola, for up to **20 rounds**.
  - It stops when two fractions are closer than `0.05 / length × 0.02`,
    or all three lie within `0.05 / length` (5 cm of the piece).
  - A fit that falls outside 0..1 is replaced by a random fraction. After
    more than 3 of those it gives the best end, held to 0..1.
- Traced: **distance left** (`PathCursor_HasDistance` 0x822E2F30):
  whether a distance fits in what remains of the current piece (its
  length × (1 − t)) plus the pieces after it.
- Traced: **strongest percepts** (`PerceptTop16_Add` 0x822E3C78).
  - A person keeps the 16 percepts with the highest feeling
    (`Percept_GetFeeling`, [ai-minds.md](ai-minds.md)).
  - When the list is full, a new one replaces the lowest only if it is
    higher.
  - `PerceptTop16_CrowdFactor` 0x822E3D60 gives
    `1 / (1 + Σ 4 / (d² + 4))` over those within **4 m** (d² < 16).
    Inferred: it slows or spreads a person among others.
- Traced: **move parameter defaults** (`MoveParams_Init` 0x822E2318).
  These are the same values `Mind_Ctor` sets
  ([road-follower-and-mind-setup.md](road-follower-and-mind-setup.md)),
  in this order: 2.0, 2.0, 2.0, 0.6, 0.9, 0.2, 0.5, 0.4 (record +0x68
  to +0x98). The init function belongs to that record, so the values
  are one block. Open: which is which.
- Traced: **three-ray probe** (`Probe_ThreeRays` 0x822E3E30).
  - It casts three parallel rays from a point to another point in one
    batch (0x82166510, world 0x831334C8):
    - one raised 0.2 on the third axis;
    - two offset ±0.1732 on the first axis and raised 0.1.
  - It returns the nearest hit. Inferred: a body-wide line check
    between two places.
- The port: `path_curve.rs` draws authored paths with the same Hermite
  pieces. It has no trail of its own: no 0.55 m spacing, no corner
  nodes, no tension factor, no closest-point search. The soldiers in
  `npc.rs` move between points directly.

## Helpers (recovered code)

- `PathList_CutBetween` 0x822E5E00 and `PathList_Splice` 0x822E5F50 cut
  a run of nodes out of a list and join one list onto another.
- `PathNodes_SweepPending` 0x822E7AE0 releases nodes on the pending list
  (+0x1584) that are not on the active list (+0x12A8).
  `PathPool_Reset` 0x822E4B90 empties the pool's blocks.
- `Object_NearLinkedWithin1_5m` 0x822E0128 checks an object against the
  object its record (component 0x83656720) names. It is true when the
  value in component 0x83652A0C exceeds the one in 0x83656474 by at
  least 1.0, and the two are within **1.5 m** flat. Open: the
  components.
- `PerceptKind_IsKind40` 0x822E20D8, `PerceptKind_IsKind18` 0x822E2198
  and `PerceptKind_IsKind10` 0x822E21F8 test a percept's kind bits.
  `PerceptHandler_FireLines` 0x822E1CE0 (named earlier) keeps the 16
  nearest flagged people.
- `Object_GetBodyMotion` 0x822E3008 reads six values from the physics
  body (Inferred: linear and angular velocity). `Mind_CurrentActionId`
  0x822E3C08 reads the running action's id unless it reports done.
- `Box_Corner` 0x822E47C0 gives one of a box's eight corners.
  `HashSet512_Remove` 0x822E7BD0 removes from an open-addressed set of
  512. `TimedMap64_Add` 0x822E7EE0 and `TimedMap64_Remove` 0x822E7FB0
  keep up to 64 (object, value, kind) entries.

## The port today

| What | 360 | Rust |
|---|---|---|
| Trail point spacing | not closer than √0.3 m | the same (`m2-engine` `path_trail.rs`, 2026-12-09): the scripts' `PathMove` routes for people (`People::walk`) and vehicles (`Paths::start`) go through it, as `MindPathMove`'s way puts a path's nodes in the mover's list one by one (0x822C1390 → 0x822E53C0 → `PathList_Append`) |
| Corner nodes | tangent sum² ≤ 0.2 | the same (`path_trail.rs`) |
| Tangent scale | length × 2(1 − k) | the same for trails (`path_trail.rs`); chord for authored paths |
| Closest point on a piece | 3-point parabola search, 20 rounds | the same (`path_trail.rs`) |
| Crowding | 1 / (1 + Σ 4/(d² + 4)) within 4 m | not checked |

## Port checklist

1. When a person follows a computed path, keep it as a trail of nodes
   at least √0.3 m apart, with tangents from the unit sum of the legs,
   and corner nodes where the sum's squared length is at most 0.2.
2. Measure each piece over 8 points, and scale the Hermite tangents by
   that length times 2(1 − k).
3. Find the closest place on a piece flat, from t = 0, 0.5 and 1, for up
   to 20 rounds.

## Measurement

Coverage: 28 functions newly cited and named (tag `pathspline-2026-12-02`;
`PerceptHandler_FireLines` was already named and cited): 7,854 to 7,882
of 38,832 functions (20.23% to 20.30%).

For the port: send a soldier along a path that doubles back and compare
the trail's node count and the corner (360: a corner node where the path
turns back).

## Still open

- What k is and who passes it.
- Which of the move parameter defaults is which.
- The components behind `Object_NearLinkedWithin1_5m`.
