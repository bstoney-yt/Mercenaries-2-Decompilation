# Air strikes: ordnance fuses and the flyby's height

Added 2026-12-28. For this subject it replaces what [GAPS.md](../GAPS.md)
says in row 19 of the ranking and row 15 of the port queue. The traced
functions are in [support-strikes.md](../support-strikes.md). It takes over
from draft PR 1653.

## Ported

| Behaviour | Original (Traced) | Ours |
|---|---|---|
| Fuse names | the first letter, in either case; `p` only for `SpawnTargettedOrdnance`; no value is -1; anything else is impact (0x82314B20, 0x82314D20) | `m2-game` `airstrike.rs` `Fuse::of` |
| `time`, `distance` | the value less the frame's time, or less the way flown; off at 0 or less (0x82391678) | `m2-alpha` `strikes.rs` `fuse_goes_off` |
| `proximity` | off with the target's place within the value; a target that is gone makes it impact (0x82391678) | the same, `follow_targets` |
| `obstructed` | what last frame's ray met is within the value of where it is now; or, heading down, the point the value ahead is at or under the water (0x82391678, 0x821D15A0) | the same |
| Flyby speed | 200 m/s when none is given (0x823158D0) | `airstrike.rs` `FLYBY_SPEED` |
| Flyby start and height | the start kept inside the map; start and mark raised over the ground and objects at the **start** (0x82392AE8, 0x823953D8) | `strikes.rs` `over_start` |

What the shipped scripts use (from samples, the Xbox 360 scripts): fuses
`impact`, `distance` and `obstructed` (the cluster bomb), and a speed in
every `Flyby` call. None uses `time` or `proximity`, so in play only the
`obstructed`, `distance` and flyby height changes can show.

Draft PR 1653 differed from the 360's code in three places, not carried
over: it raised the flyby over what stands at its **mark**; its
`obstructed` fuse tested the point ahead against the **ground**; and it
took the ray's length from where the ray was cast, one frame back. Its 1 m
target radius for `proximity` was invented.

## Inferred

- A fuse is tested on where the ordnance has come to, after its move.
- The search at a flyby's start finds the terrain whenever the ground is
  less than half the plane's size under it. The 360 raises such a start,
  and the mark, only through that search (0x82392D54); its direct ground
  check raises only a start at or under the ground (0x82392CB8). Ours
  makes one rule of the two.
- Every plane has the size 10 m, the 360's value for one with no physics
  record; it reads others' from the record's +0x90.

## Not ported

- `proximity` also looks the value ahead for its target's collision shape
  (0x823959D0); ours goes by the target's place alone.
- Vehicles and loose things at a flyby's start do not raise it; placed
  objects and the ground do.
- The plane's state 1 (0x82393010), which reshapes the path against what
  is in its way, its lead-in, state 3, and states 4 and 5's drops.
- Missiles with other fuses follow a moving target only when it is the
  laser's; the 360's homing asks for its target's place as it goes
  (0x82293280, 0x822951B0) and stops homing when there is none.
- Sticky designators: the link to the part hit and `OnDesignate`
  (0x8228B160).

**Play check:** call a cluster bomb on a building, on open ground and on
the sea. It should open about 30 m over each, and the plane should come in
from the same height as before over open country. Then call a strike that
flies in beside a hill: the plane should not start inside the hill.
