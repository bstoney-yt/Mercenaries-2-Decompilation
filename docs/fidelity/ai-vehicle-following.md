# AI vehicle driving: path following, the Follow role, convoys and escorts

This page finishes the map of how the 360 program's AI drives vehicles.
[ai-driving.md](ai-driving.md) already covers road traffic, lanes and how a
road driver reacts to a car ahead, and most of the driving core is ported.
This page covers what was still unmapped:

- how the path follower picks the point a driver steers at, and how far
  ahead it looks (the "reach" that grows with speed);
- how a driver gives up when it stops making progress;
- the forward ray the follower casts along the path;
- the `Follow` role: keeping near a leader on foot, and riding with them;
- how convoys and escorts are built (they are scripted, not a separate
  engine system).

It closes with one table of the whole AI driving picture (road following,
chase, avoidance, pedals, convoys) and where each part lives in the port.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `driving2-2026-12-02`).

## The whole picture

| Part | 360 | Port | State |
|---|---|---|---|
| Steering toward a point, speed asked, throttle and brake | 0x822AC008 | `m2-engine` `car_driver.rs` | Ported |
| The car's input record (pedal, brake, handbrake, wheel, gear) | 0x82189AC8 | `car_driver.rs` (`CarInputs`) | Ported |
| AI handling record (MaxSpeed 200, grips, brakes 5) | see [vehicle-physics.md](vehicle-physics.md) | `m2-engine` vehicle setup | Ported |
| Road traffic: lane, speed, car ahead, probe box | 0x822AAD80, 0x822B9440, 0x822B90A0 | `road_driver.rs` | Ported (lanes and reactions: see ai-driving.md checklist) |
| Chase: `CarPursue` runs the target down | 0x822ADE08 | `car_driver.rs`, `m2-alpha` `pursuers.rs` | Ported |
| Fighting from the car: `CarAttack` | 0x822ACB28 | `car_attack.rs` | Ported |
| Path search round obstacles | 0x822E64A8, 0x822E79F8 | `path_search.rs` | Ported |
| `MindPathMove` speeds and haste | 0x822B4538 | `path_move.rs` | Ported |
| Boat avoidance, boat and tank controllers | 0x822A7858, 0x822A7C30, 0x822B5B98 | `m2-alpha` `traffic.rs` | Ported |
| **The follower's reach and point search** | 0x822AC008, 0x822E2770 | `path_search::lookahead` | **Simplified** (below) |
| **Giving up when stuck** | 0x822E2770, 0x822B4538 | none | **Missing** |
| The follower's forward ray | 0x822E2770, 0x822BED80 | `m2-alpha` `npc.rs`, on foot | Not for cars (Inferred, below) |
| **`Ai.Role` `Follow`** (distances, priority, riding along) | 0x82310C08, 0x8230F770, 0x822D12A8 | `m2-game` `api.rs` → `Command::Follow` | **Partial**: only MoveDistance, on foot |
| Convoys and escorts | scripts | `Ai.Goal` `PathMove` (`path_order`) | Ported as script commands |

## The path follower (`PathFollower_Update`, 0x822E2770)

Every vehicle (and person) that moves along a found path has a follower
record. In a vehicle's mind it sits at +0x2C4; the point it hands the
driver is at follower +0x18 (mind +0x2DC). `CarMove` (0x822AC580) drives
toward that point at 15 m/s through `CarMove_Drive` (0x822AC458), which
takes the follower's point when the mind's +0x360 has bit 0x40 set and its
own target (+0x370) otherwise, and stops the car when the mind says it has
arrived (0x822BECB0). The road driver (0x822AAD80) uses the same point.
**Traced.**

### The reach (follower +0x80, mind +0x344)

The driver (0x822AC008) writes the follower's reach `L` every think, before
the follower runs. **Traced:**

- While the mind's +0x320 is under 0.5, `L` is 3 m.
- Otherwise `L = 1.5 × w × clamp(3 + (M − 3) × 0.025 × s, 3, M)`, where
  `w` is the width of the vehicle's box (+0x2AC less +0x2A0), `s` is its
  speed along its heading (m/s), and `M` is 8 when the mind's +0x1C has bit
  0x200000 set, else 6.5.

So a car 2 m wide looks 9 m ahead when slow, and the reach grows by
0.0375 × (M − 3) × w per m/s until it caps: at 6.5 the cap (19.5 m for that
car) comes at 40 m/s, at 8 (24 m) also at 40 m/s.

The port uses a different number here: `path_search::lookahead` is the
follower's search window `R0` (below), not `L`, and the port steers at the
point `R0` along the way. `car_driver.rs` notes +0x344 as unused. This is
the biggest driving gap on this page: at 20 m/s a 2 m car in the 360 aims
about 14 m ahead; the port aims about 3 m ahead.

### Finding the point

**Traced** (0x822E2770):

1. **Window.** `R0 = max(3, half the largest side of the box, speed × dt)`.
   The follower finds the nearest point of the path to the vehicle within
   that window (0x822E5B40).
2. **Off the path, look closer.** `d'` is how far the vehicle is off the
   path, less the stretch's half-width (+0x20 of the stretch). When `d'` is
   above zero the reach shrinks: `L ← L × k / (d'² + k)` with
   `k = (0.5 L)²`. One half-reach off, the reach halves. So a car knocked
   off its line aims back at the path close by, instead of cutting a long
   diagonal.
3. **Step along.** From the nearest point it steps along the path
   (0x822E24C0), first by `0.4 × R0`, then each time by
   `max(0.7 L − distance, 0.1 L)`, and takes the first point whose flat
   distance from the vehicle is at least `0.7 L`. It searches up to `2 L`
   along the path; at the path's end it takes the end.
4. **No going back.** With the follower's flags 0x80 or 0x40 set and 0x10
   clear, a new point behind the old one along the path is refused (the old
   one is kept).
5. It keeps the cosine between the vehicle's heading and the way to the
   point at +0x60, and the point's projection along the path at +0x5C.

### Giving up when stuck (follower +0x64, mind +0x328)

**Traced:** each think the follower's stuck time drops by `5 × dt` when the
point moved on along the path, and grows by `dt` when it did not (never
below zero). Two readers:

- `MindPathMove`'s think (0x822B4538): when its task record's limit
  (+0x28) is above zero and the stuck time is above it, the task ends with
  result 4 (failed). Where the limit is set for each caller is **Open**.
- The road driver's way back to the road (0x822ABC90) reads it to decide
  that the way back has failed.

### The forward ray

**Traced:** when the follower's flag asks for it and either its timer
(+0x6C) or its distance budget (+0x68) has run out, it casts a ray from the
point along the vehicle's up axis × 1.1 toward the point ahead, at most
`1.4 L` long, against collision filter 0x6008651E (through 0x82166880, the
same cast `path_search.rs` uses). The hit goes to +0x74. The timer then
resets to 0.5 s (plus a random part when the ray was clear) and the budget
to `L`. Its reader is 0x822BED80, which runs the follower for every mind with a
path: it cuts the blocked stretch out and starts a path search round what was
hit. The flag it passes for the ray is that the top byte of the mind's +0x14 is
0. **Inferred:** that is someone on foot (the boats' tasks test the byte for 4),
so no car does this; in the road driver the car-ahead probe box (ported) does
the avoiding.

## The `Follow` role

`Ai.Role{Role=..., ...}` (0x82310D50) parses its table in `AiRole_Parse`
(0x82310C08). **Traced:**

| Role | Hash | Mode (+0x730) |
|---|---|---|
| Follow | 0x4580EAAE | 1 |
| Patrol | 0x58595423 | 2 (from the AiPatrol store 0x83652584, `Goals_SetPatrol` 0x822D0AD0) |
| Guard | 0x3E9C1E0C | 2 with a Target |
| Idle | 0xB4DA003B | 0 |

`Priority` is the usual priority word, scaled by 0.9 (default 4.5).
`AiRole_ParseFollow` (0x8230F770) fills the role record and
`Goals_SetRole` (0x822D6648) copies it to the mind's goals at +0x720:

| Field | Offset | Default |
|---|---|---|
| Target | +0x720 | (needed) |
| MinDistance | +0x724 | 2 (no reader found: **Open**) |
| MoveDistance | +0x728 | 7 |
| MaxDistance | +0x72C | 30 |
| Mode | +0x730 | 1 |
| Priority | +0x734 | 4.5 |
| Callback, CallbackData | +0x738 | none |
| IdlePriority × 0.9 | +0x740 | |
| HardPriority | +0x744 bit 0x40 | off |

### What a follower does (`Goals_FollowMode`, 0x822D12A8)

**Traced**, each think:

1. The leader is dead or gone: the callback gets `targetdead`.
2. The leader is hostile: the callback gets `targethostile` (with no
   callback, the mind gets AI message 0x253CFD09).
3. Farther than MaxDistance: the callback gets `targettoofar`.
4. The leader is on foot:
   - if the follower is in a vehicle (+0xFF4), it posts goal 0x1D (get
     out) at the role's priority;
   - within MoveDistance it does nothing;
   - else it posts goal 0x20 (move to) to the leader's position (kept at
     goal +0x764), at `priority × (1 − k / (d² + k))` with
     `k = 0.25 × (MaxDistance − MoveDistance)²`, so the urge rises
     smoothly with distance; with HardPriority set it is the full priority.
5. The leader is in the follower's vehicle: nothing.
6. The leader is in another vehicle the follower can use: it looks for a
   seat (0x8229D840, first the next seat up, then down) and gets in
   (0x822D2DD8); with no seat, the callback gets `cantenter`.

The port's `Command::Follow` reads only MoveDistance (default 4, which is
invented; the 360's is 7) and has no MaxDistance give-up, no priority curve,
no getting out or riding along, and none of the callbacks.

## Convoys and escorts are scripted

**From samples** (the game's mission scripts): a convoy is each vehicle
given its own `Ai.Goal{Goal="PathMove", Target=<path>, Haste=..., Priority="HiPri"}`
on a shared path (one setup uses the path `oc001.pth.rabbit` at Haste 0.4,
one goal per vehicle). There is no convoy object, no spacing rule and no
leader in the engine: spacing comes from each driver's own car-ahead
reaction on the road and from the start positions. **Traced** that no other
convoy code exists: the only path goal is `MindPathMove` (0x822B4538).

An escort is a passenger deployed with `Ai.Deploy{Role="Passenger"}` and
then `Ai.Role{Role="Follow", Target=<player>, MinDistance=10,
MoveDistance=12, MaxDistance=50, Priority="medPri"}`, so it rides with the
player while they drive and gets out and walks after them on foot (step 4
and 6 above). **From samples.**

## Port checklist

1. Give `car_driver.rs` the reach `L` (3 m below the +0x320 gate, else
   `1.5 × width × clamp(3 + (M − 3) × 0.025 × s, 3, M)`, `M` 6.5 or 8) and
   use it, not `R0`, for the follower's point. Keep `R0` only as the
   nearest-point window.
2. The point search: shrink `L` off the path (`k = (0.5 L)²`), step from
   `0.4 R0` by `max(0.7 L − d, 0.1 L)`, take the first point at least `0.7 L`
   away within `2 L` along, never step back when the flags say so.
3. The stuck time (−5 dt when the point moves on, + dt when not) and
   `MindPathMove` failing with result 4 above its limit; route that failure
   to the scripts' PathMove callback like the other results.
4. The forward ray along the way (`1.4 L`, filter 0x6008651E, 0.5 s timer,
   budget `L`), kept for when its reader is found.
5. `Ai.Role` `Follow`: read MinDistance, MoveDistance (7), MaxDistance
   (30), Priority × 0.9, HardPriority, IdlePriority, Callback; fix the
   default 4 → 7.
6. The follow think: dead / hostile / too-far callbacks, the move-to
   urge `priority × (1 − k/(d² + k))`, getting out when the leader is on
   foot, getting into the leader's vehicle (seat up, then down) or
   `cantenter`.
7. Patrol and Guard roles through the same parser (mode 2), and `Idle`
   ending it (mode 0).

## Measurement

Before: the port's AI car on a route aims `max(3, half side, speed × dt)`
ahead, about 3 m for a 2 m car at 20 m/s. After item 1: about 14 m (14.25) for the
same car (`1.5 × 2 × clamp(3 + 3.5 × 0.025 × 20, 3, 6.5) = 3 × 4.75`). A
unit test can pin both the formula and that value. For item 6: an escort
deployed with the samples' settings stands still within 12 m, walks
after the player beyond it, and reports `targettoofar` beyond 50 m.

## Function index

| Address | Name | Role |
|---|---|---|
| 0x822AC008 | (driver, ported) | Writes the reach `L` to mind +0x344 |
| 0x822AC458 | `CarMove_Drive` | Drives toward the follower's point or the mind's target |
| 0x822AC580 | (CarMove think) | Calls it at 15 m/s |
| 0x822B4538 | (MindPathMove think) | Fails with 4 when stuck past its limit |
| 0x822ABC90 | (road driver's way back) | Reads the stuck time |
| 0x822E2770 | `PathFollower_Update` | Window, shrink, point search, stuck time, ray |
| 0x822E24C0 | `PathFollower_StepAlong` | Steps a distance along the path |
| 0x822E5B40 | `PathFollower_Nearest` | Nearest point within the window |
| 0x82310D50 | (`Ai.Role` native) | |
| 0x82310C08 | `AiRole_Parse` | Role word, priority, mode |
| 0x8230F770 | `AiRole_ParseFollow` | Follow's table |
| 0x822D6648 | `Goals_SetRole` | Copies the record to goals +0x720 |
| 0x822D0AD0 | `Goals_SetPatrol` | Patrol from the AiPatrol store |
| 0x822D12A8 | `Goals_FollowMode` | The follow think |
| 0x8229D840 | (seat search) | |
| 0x822D2DD8 | (enter vehicle goal) | |

## Still open

- Who writes the mind's +0x320 (the 0.5 gate on the reach and the driver's
  5 m/s cap). The only nearby store at that offset (0x822EB658, writing
  −100) belongs to another class (table at 0x820D32D8), not the mind.
- What the top byte of the mind's +0x14 says, beyond the boats' 4 and the 3 that
  0x822C1598 tests for.
- Each caller's stuck limit for `MindPathMove` (its task record +0x28).
- MinDistance: parsed and stored, no reader found.
