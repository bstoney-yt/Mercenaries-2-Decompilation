# Support and air strikes: designators, ordnance, fuses, helicopter deliveries

This page maps what the engine does when support is called in. It follows [factions.md](factions.md) (the support menu and the
script side) and [flight.md](flight.md) (how a strike plane flies its
curve and drops). Here:

- how a strike is called and aimed (smoke, laser, satellite designators);
- the `Airstrike` natives the strike scripts use, read in the 360's code;
- the ordnance's fuses and when a bomb goes off;
- the payload patterns (cone, carpet line);
- the flyby's path;
- helicopter delivery and pickup;
- costs and cooldowns;
- a port checklist.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md): **Traced**, **Inferred** and
**Open**. Names in `code font` are the names now given to these functions
in the project's Ghidra database (2026-12-02, tag `support-2026-12-02`).

## Who does what

| Piece | Side | Port |
|---|---|---|
| Support menu, shop, prices in cash and fuel, stock, free items | scripts (`MrxSupportData`, `MrxPmc`, `MrxSupportManager`) | the game's scripts, run as they are (`m2-game` `support.rs`) |
| Calling in: hand over a designator, wait for the mark | scripts + `Airstrike.EquipDesignator` | `airstrike.rs`, `m2-alpha` `support.rs` |
| Each strike's run (which plane, when to drop, what) | one script per strike (`MrxClusterBomb`, `MrxCarpetBomb`, `MrxSatelliteGuidedBomb`, ...) | the game's scripts |
| Plane flight | engine | [flight.md](flight.md); `strikes.rs` |
| Ordnance launch, fuses, cone and carpet patterns | engine (`Airstrike.*`) | `airstrike.rs`, `strikes.rs` (partly; checklist below) |
| Helicopter delivery and pickup | engine AI tasks, started by `Ai.Deliver` and script goals | `flights.rs`: flight **invented** today |

**Costs and cooldowns.** Traced as script-only: no engine code reads the
support data, and the engine has no support timer (see
[factions.md](factions.md)). Prices, fuel and any wait between calls are
in `MrxSupportData` and `MrxSupportManager`, which the port already runs.

## Designators

**Traced.**

- **Equip** (`Designator_Equip` 0x82290898, for
  `Airstrike.EquipDesignator(owner, template, callback, now)`): only when
  the owner's usable slot is free (not busy, not reloading, nothing
  pending). It spawns the designator template at the owner, puts it in
  the inventory flagged as a designator (bit 0x40 of the inventory
  record +8), and keeps the callback (table 0x83656838). With `now`
  true, it fills its ammunition flag (+0x24 of store 0x83656194), tells
  a co-op partner (message kind 8), and switches to it at once. A
  thrown designator (record kind 2 in store 0x836524A0) held while the
  owner is in state 0x614DB965 is queued as an event (0xC5D6BCB4)
  instead. Answers the designator's guid.
- **Remove** (`Designator_Remove` 0x82290D18): drops the held usable when
  it is flagged as a designator.
- **Refill** (`Designator_Refill` 0x82285AF8): refills the designator and
  every object linked to it (link table 0x83656008).
- **Whose call** (`Airstrike.FindDesignatorOwner` 0x82315C60): the owner
  guid that thrown objects and projectiles carry (store 0x83656720,
  `RuntimeOwnerGuid`). The smoke grenade's own script
  (`MrxSupportManager`) asks this when it lands.
- **Sticking designators** (`LaserDesignator_Attach` 0x8228B160; the
  name is historical). Round 64 found that this code runs from the
  impact handler 0x8228B5F0 for any object with the `Sticky` component
  (store 0x83655460), not for the laser. A sticky designator that hits a
  body (not kind 1 or 12) is linked to the hit part's hardpoint (link
  table 0x83656008), so it moves with the target. Then the script event
  `OnDesignate` runs with the designator, its owner and the object hit.
- **Laser**: see "The laser designator" below.
- **Satellite**: script-driven; see `m2-alpha` `support.rs`.

## The laser designator (round 64)

**Traced** unless marked. The laser is a gun mode: `Gun_Update`
0x8227F958 drives it for a gun whose flag byte +0x26 has bits 0x30 both
set. Its state is the `RuntimeLaserDesignator` record (store
0x83656FF8). The flag byte's bit 7 means the laser is on and bit 6 is
the HUD's state; +4 is the lock timer and +8 the target object.
`LaserDesignator_Update` 0x823911F0 (renamed this round) runs it each
frame.

- **Target object.** On first use it spawns a homing-target object
  (`HomingTarget_Spawn`) at the gun's place and keeps its guid. Guided
  ordnance can home on this object.
- **Turning on.** The laser is on while fire is held and the gun has a
  valid aim. Inferred: the condition is a record in store 0x83657FA8
  with its +0x10C set. Turning on:
  - resets the timer to 0;
  - shows the target object (clears its hidden bit 0x40);
  - sends the HUD event `LaserState` with `bActive` true and
    `nTime` 1.0.
- **Beam.** Every frame the laser is on, `Gun_UpdateTargetMarker`
  0x82391090 moves the target object to the end of the gun's aim, and
  the HUD marker is set there.
- **Lock time: 1.0 s.** The timer adds the frame time while the laser is
  on. On the frame it first reaches **1.0 s** (0x820BAEE8), the
  designator's script callback runs once with the target object. The
  callback is the one stored by `Airstrike.EquipDesignator` (store
  0x83656850). The gun is then flagged done (store 0x83656838). Moving
  the beam does not reset the timer; only turning the laser off and on
  again does.
- **After the lock** the laser can stay on, and the target object keeps
  following the beam. Inferred: a guided strike keeps tracking where
  the player points until release.
- **Turning off.** The target object is hidden again and the HUD gets
  `bActive` false.
  - Before the lock (timer under 1 s): nothing else happens, and the
    next press starts again from 0.
  - After the lock (timer 1 s or more): the designator is taken from
    the owner's hands (`Designator_Remove`), an event goes to the queue
    at 0x8357F9B8 with the target object, and the target guid is
    cleared.
- **Placement.** The strike itself is placed by the mission script from
  the target object it is handed. The engine supplies only the object
  and keeps it on the beam.

**Port:** `m2-alpha` `support.rs` uses an invented `LASE_TIME` of 1.5 s.
It resets the hold whenever fire is released or the aim is lost, and it
ends the call at the lock with a fixed point. The 360 locks at 1.0 s and
keeps a target object on the beam until the laser is released.

## Ordnance

**Traced.** `Airstrike.SpawnOrdnance` (0x82314B20) reads: template (name
or guid), position, velocity, fuse name, fuse value (default −1), owner,
callback. `Ordnance_Spawn` (0x82391B88):

- The launch direction is the velocity's direction. The speed is the
  velocity's length, **replaced by the template's projectile speed when
  that is above 0** (store 0x83652918 +8).
- An owner in a seat is replaced by the vehicle it controls (0x83657FA8).
- The projectile is launched (flag 0x20000000) and gets a fuse record in
  store 0x83656754 (`RuntimeAirstrikeProjectile`): +0 fuse value, +4 fuse
  kind, +8 callback, +0x10 last position, +0x1C target, +0x20 pending
  ray. The owner is marked as a noise maker of class 5.

The fuse kind is the fuse name's first letter: `d` 1, `t` 2, `o` 4,
anything else 0. `SpawnTargettedOrdnance` (0x82314D20, reading: template,
position, launch, **target**, fuse name, value, owner, callback) also
knows `p` 3, and `Ordnance_SpawnTargeted` (0x82391DA0) gives the record
its target and starts homing on the target's transform (table
0x83656F48, turn rates from the template ×0.01745).

**Each frame** (`Ordnance_FuseStep` 0x82391678, from the component update
0x8240ADF8):

| Kind | Name | Goes off when |
|---|---|---|
| 0 | impact | never here: only by hitting something |
| 1 | `distance` | the value, less the distance flown each frame, is used up |
| 2 | `time` | the value, less dt each frame, is used up |
| 3 | `proximity` | the target is within the value, or the line from the bomb along its facing for the value meets the target; a lost target turns it into impact |
| 4 | `obstructed` | last frame's ray (along the facing, for speed × dt × 2 + the value) hit something within the value; or, falling, the point the value ahead is under the ground |

On going off, the callback hears the ordnance's guid, and the ordnance is
told to detonate (message queue 0x831AD128).

**Inferred:** `t` is "time" (no script passes it; the code subtracts dt).

## Payload patterns

**Cone** (`Airstrike.ConeSpawn` 0x82314FB0 → `Ordnance_ConeSpawn`
0x823923B8). **Traced.** Reads template, position, direction, cone in
degrees, **speed (a number), then count (a whole number)**. For each of
`count`:

- r = 0.85 + random × 0.3;
- turn around the direction = (i − 1 + r) × 2π ÷ count (so evenly round,
  with jitter); tilt from the direction = r × cone;
- it starts 2 m out along that way (or 1.1 × the template's size);
- it goes as a projectile, or as a marked object (flag 0x40) when the
  template is not one;
- its speed is that way × speed × r.

**Carpet line** (`Airstrike.SpawnCarpetBombLine` 0x823150D0). **Traced.**
Reads position, heading in degrees, owner, template (default the carpet
bomb), count (default **16**), spacing (default **3 m**), velocity
(default (0, −70, 0)). For i from −count/2 to count/2 − 1:

- the bomb's place is i × spacing along the heading's sideways axis from
  the position, plus jitter in world axes: ±spacing × 0.25 in x,
  ±spacing in z, and up to a tenth of the fall speed in height;
- its fall speed is the velocity's y × (0.75 + random × 0.5);
- it is spawned as ordnance with an impact fuse.

It answers x and z of the position moved by `spacing` along the heading,
where the scripts start the next line.

## Flyby

**Traced** (`Airstrike.Flyby` 0x823158D0 → `Airstrike_Flyby`
0x82392AE8). Reads vehicle (template name or guid), x1, z1, x2, z2,
altitude, speed (default **200**), callback. The start is (x1, altitude,
z1) and the target (x2, altitude, z2): both at the given altitude, which
answers what `airstrike.rs` had as Inferred.

- The plane is spawned at the start, marked (flag 0x40), and its physics
  record's +0x19C set to 0 (Inferred: its gravity factor).
- Its size is its physics record's +0x90 (10 when it has none).
- The path's height over the target is raised to clear what is there:
  at least the ground plus half its size, and over every object within
  half its size of the target, that object's top plus half its size.
- Its path is start, target, and the same distance on past the target,
  climbing by a quarter of that distance. It goes into the plane table
  0x836567A0 at state 1 and flies as [flight.md](flight.md) describes.

## Helicopter delivery and pickup

**Traced.** `Ai.Deliver(heli, position, value, flag)` (0x82311C50) posts
the helicopter's mind a goal of kind 0x1A at priority **5**, decay 1,
with the drop point, `value` (+0x3C, default 0) and `flag`. The planner
runs `HeliDeliver` (think `TaskHeliDeliver_Think` 0x822AFA18). Each
think, for a helicopter mind with a goal:

1. **Blocked** (`Heli_AvoidBlocked` 0x822AE888): if its way is blocked, it
   sidesteps 10 m to the side at 0.8 speed.
2. **Nothing on the cable** (winch flag 0x40 clear): it flies away 1000 m
   straight ahead (`Heli_FlyAway` 0x822AF900). The task is done.
3. **Hover drop** (`value` 0):
   - farther than its arrival radius (+0x2C0) across the ground: fly to
     the point (`Heli_FlyTo` 0x822D43A8);
   - within 2 m, with the cable out (flag 4) and the load's hanging
     height at or under the point's: press the winch button twice
     (`Heli_PressWinch` 0x822D3238, action 0xB422F25E) to let go, and
     settle at its cruise height (+0x58);
   - otherwise hover over the point (`Heli_HoverAt` 0x822D39F0).
4. **Drop on the move** (`value` not 0):
   - aim at a point ahead: 0.75 × the distance left, at most **50 m**;
     within **10 m**, hover;
   - work out where the load would land: its fall time is
     √(height above the point × 2 ÷ 9) (gravity 9), and it carries on
     at the helicopter's velocity for that time;
   - let go when the helicopter is slow (speed² < 1) and the load is
     within **5 m**; or when it is heading at the point, under **20 m**
     above it, within **30 m** across the ground, and the predicted
     landing is within **15 m**.

**Pickup** (`TaskHeliPickup_Think` 0x822AFF88). Traced:

- It aims at the middle of the target's bounds (or its position).
- It stops when the target is destroyed (health in store 0x83656558 at
  0 or below).
- It flies to the target until within the arrival radius; then lowers the
  cable if it is not out (`Heli_PressWinch`); when the winch holds the
  target (+0xBC), it marks it (flag 8) and climbs to 1.5 × the load's
  height (`Heli_SettleHeight` 0x822D35A0); it hovers over the target
  meanwhile.

**Flying** (`Heli_FlyTo` 0x822D43A8). Traced in outline: it turns its
heading and pitch towards the point at most π/2 × dt a frame (dt capped
at 1/30 s); the speed it asks for is held to 50 m/s and slowed near the
point; it then hovers there (`Heli_HoverAt`, which eases in over the last
of its slowing distance and settles within 0.5 m). **Open:** the exact
slowing curve (0x822D3CB0, 0x822D40E0).

**Inferred:** the second press in a hover drop is the winch's "let go"
(the winch's own handling of 0xB422F25E is in `winches.rs`).

## Port checklist

1. **`ConeSpawn` argument order.** The 360 reads speed, then count; the
   port reads count, then speed. Swap them, and spread the bomblets as
   above (evenly round with jitter, tilt r × cone, speed × r, 2 m out),
   not over the cone's cap at random.
2. **Carpet line.** Centre the line on the position (i from −count/2),
   along the heading's sideways axis, with the jitter and fall speeds
   above; defaults 16 bombs, 3 m, (0, −70, 0).
3. **Ordnance speed.** Use the template's projectile speed when it has
   one.
4. **Fuses.** Add `time` and `proximity`, the obstructed fuse's ray and
   ground test, and the lost-target fallback.
5. **Flyby.** Default speed 200; raise the path over objects at the
   target; carry on past the target climbing.
6. **Helicopter delivery.** Replace `flights.rs`'s invented flight with
   the hover drop and the drop on the move above, and fly away 1000 m
   once empty.
7. **Helicopter pickup.** As above.
8. **Laser.** Lock at 1.0 s of laser time (not the invented 1.5 s), hand
   the script a target object that follows the beam until release, and
   take the designator away on release after a lock. Sticky designators
   link to the hit part and fire `OnDesignate`.

**Measure:** a unit test with a cone of 10 at speed 40 and cone 30°:
every bomblet's speed is within 34..46 m/s and its tilt within
25.5..34.5°, and they go round evenly (one per 36°, ± a third of that).
Today's port reads it as 40 bomblets at 10 m/s. And a hover-drop test:
the helicopter lets go only within 2 m of the point.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82391B88 | `Ordnance_Spawn` | Launch, fuse record |
| 0x82391DA0 | `Ordnance_SpawnTargeted` | The same, with a target and homing |
| 0x82391678 | `Ordnance_FuseStep` | Each frame's fuse test |
| 0x823923B8 | `Ordnance_ConeSpawn` | Cone of bomblets |
| 0x82392AE8 | `Airstrike_Flyby` | Spawn a plane, set its path |
| 0x82290898 | `Designator_Equip` | Hand over a designator |
| 0x82285AF8 | `Designator_Refill` | Refill it and its links |
| 0x822F9128 | `AiMgr_PostGoal` | Post a goal to an agent's mind |
| 0x822AE888 | `Heli_AvoidBlocked` | Sidestep when blocked |
| 0x822AF900 | `Heli_FlyAway` | Fly 1000 m ahead |
| 0x822D43A8 | `Heli_FlyTo` | Turn and fly to a point |
| 0x822D39F0 | `Heli_HoverAt` | Hover over a point |
| 0x822D3238 | `Heli_PressWinch` | Press the winch action |
| 0x822D35A0 | `Heli_SettleHeight` | Settle at a height |
| 0x822D3370 | `Heli_SteerYaw` | Yaw input towards a heading |
| 0x8282EEB8 | `MusicDeck_Init` | A deck's start state (fade 1.5 s) |

Already named: `TaskHeliDeliver_Think` 0x822AFA18, `TaskHeliPickup_Think`
0x822AFF88, `TaskHeliLand_Think` 0x822AF3D8, `LaserDesignator_Attach`
0x8228B160, `Designator_Remove` 0x82290D18, `lua_Airstrike_*`.

## Still open

- Who sends `Ai.Deliver`'s `value` other than 0, and what it means beyond
  choosing a drop on the move.
- `Heli_FlyTo`'s slowing curve (0x822D3CB0, 0x822D40E0).
- `HeliLand` (0x822AF3D8): not read in this round.
- The default flyby template's name (0x8307FF04 reads as empty).
