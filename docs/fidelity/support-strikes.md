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
  Its callers: the laser as it goes off after its lock (0x823911F0), her
  getting into a seat (0x822819D0), the scripts
  (`Airstrike.RemoveDesignator`) and the co-op partner's kit being
  matched (0x824A1130). A hit is none of them: only the satellite's view
  is called off by one (its map mode, 0x82441DD8, damage over 0.5).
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
| 4 | `obstructed` | what last frame's ray met is within the value of where the ordnance is now; or, heading down, the point the value ahead is at or under the **water**'s surface (`Water_HeightAt` 0x821D15A0). Else, if the template has a `ControllerVelocity` record (store 0x83652928; its speed may be 0), it casts the next frame's ray along the facing, for that speed × dt × 2 + the value |

Corrected 2026-12-28 (from the listing of 0x82391678): this table said
"under the ground" for the water test. "Used up" is at or under 0. The
target of kind 3 is lost when it has no transform any more.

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
- The start is kept inside the map less 1.5 × 20 m (`World_ClampInsideBounds`
  0x823953D8), then less 1.5 × its size.
- Its height is raised to clear what is at the **start**, not at the
  target. First, a start at or under the ground goes to the ground plus
  half its size (0x82392CB8 to 0x82392CC8); one over the ground, however
  little, is left. Then a search takes every object whose box meets the
  one half its size about the start: for the terrain, at least the ground
  plus half its size (0x82392D54 to 0x82392D7C); for any other, its origin
  plus its box's diagonal plus half its size. When that search finds
  anything, the target gets the start's height. Corrected
  2026-12-28 from the listing: both the ground query (0x82194E20) and the
  search (0x82154020) are handed the start; this page said the target.
- What is in the way of the path further on is state 1's business
  (0x82393010), which reshapes it. Not mapped here.
- Its path is start, target, and the same distance on past the target,
  climbing by a quarter of that distance. It goes into the plane table
  0x836567A0 at state 1 and flies as [flight.md](flight.md) describes.

## Helicopter delivery and pickup

**Traced.** `Ai.Deliver(heli, position, value, flag)` (0x82311C50) posts
the helicopter's mind a goal of kind 0x1A at priority **5**, decay 1,
with the drop point, `value` (default 0) and `flag`. The goal's setup
(0x822DC468, case 0x1A) stores `value` at +0xDC, or 0.5 when it is 0,
and `flag != 0` at +0x3C; +0x3C picks the drop on the move. The scripts
pass `bCareless` (or a variable) as `flag`. The planner
runs `HeliDeliver` (think `TaskHeliDeliver_Think` 0x822AFA18). Each
think, for a helicopter mind with a goal:

1. **Someone holding on** (`Heli_AvoidBlocked` 0x822AE888, a misleading
   name): with someone grappled on, or a hijacker aboard, it heads for a
   point 10 m ahead at 0.8 speed. It is not about obstacles (corrected
   2026-12-28, [gaps/helicopter-against-a-building.md](gaps/helicopter-against-a-building.md)).
2. **Nothing on the cable** (winch flag 0x40 clear): it flies away 1000 m
   straight ahead (`Heli_FlyAway` 0x822AF900). The task is done.
3. **Hover drop** (+0x3C clear):
   - farther than its arrival radius (+0x2C0) across the ground: fly to
     the point (`Heli_FlyTo` 0x822D43A8);
   - within 2 m, with the cable out (flag 4) and the load's hanging
     height at or under the point's: press the winch button twice
     (`Heli_PressWinch` 0x822D3238, action 0xB422F25E) to let go, and
     settle at its cruise height (+0x58). Which position the 2 m is
     measured from is not recorded (see [the delivery gap note](gaps/helicopter-delivery.md)). The port reads
     flag 0x04 as the load hanging steady, not the cable out; the two
     readings are still to be settled;
   - otherwise hover over the point (`Heli_HoverAt` 0x822D39F0).
4. **Drop on the move** (+0x3C set, the careless drop):
   - aim at a point ahead: 0.75 × the distance left, at most **50 m**;
     within **10 m**, hover;
   - work out where the load would land: its fall time is
     √(height above the point × 2 ÷ 9) (gravity 9), and it carries on
     at the helicopter's velocity for that time;
   - let go when the helicopter is slow (speed² < 1) and the load is
     within **5 m**; or when it is heading at the point, under **20 m**
     above it, within **30 m** across the ground, and the predicted
     landing is within **15 m**.

**Turning as it comes in.** The port's hover drop holds its heading once
within its arrival radius, and the drop on the move within 10 m
(**Invented**, 2026-12-24: without it the last turn stays set and it
spins; [gap note](gaps/helicopter-delivery.md)). Whether `HeliDeliver` sends a yaw there is not traced.

**Pickup** (`TaskHeliPickup_Think` 0x822AFF88, re-read in round 65).
Traced:

- It only runs for a helicopter (type byte 3); for anything else it ends
  at once (result 3). With someone grappled on, or a hijacker aboard, it
  heads for the point 10 m ahead as above (0x822AE888, called at
  0x822AFFE0) and keeps running (result 2). That is not about obstacles
  (corrected 2026-12-28).
- **Aim point:** the middle of the target's bounds turned into the world
  (half the sum of the bounds' corners, rotated by the body and added to
  its position); with no physics body, the target's position.
- **Distance** is measured across the ground (X and Z only) from the
  helicopter to that point, or from the hook (winch block +0xB0) once the
  hook is out (flag 0x20). While the winch holds anything (flag 0x40 and
  cargo +0xBC set) the distance counts as 0.
- **Target gone:** if the target has a health record (store 0x83656558)
  at 0 or below, the task ends (result 4).
- **Picked flag:** once it has marked the pickup (flag 8) and the winch no
  longer holds anything, the task ends (result 3).
- It presses the winch button (`Heli_PressWinch`) every think until the
  hook is out (flag 0x20).
- Farther than its arrival radius (+0x2C0): fly to the aim point
  (`Heli_FlyTo`, speed scale 1.0).
- Within it:
  - holding the target: mark it (flag 8) and settle at **1.5 ×** the
    winch block's +0xC0 (`Heli_SettleHeight`); the task ends (result 3)
    once +0x04 has passed **1.3 ×** +0xC0, else keeps running;
  - holding something else: the task ends (result 4);
  - else hover over the aim point (`Heli_HoverAt`, scale 1.0), and strictly
    inside the radius also turn to face it (0x82855A28 on its transform,
    then `Heli_SteerYaw` 0x822D3370).
- **The heights** (the mind's sense 0x822BCDC8): +0xC0 is its winch's
  `Length`; +0x10 is the helicopter's height less that, and with a load
  less 0.75 × the load's largest side too; +0x04 is how far +0x10 is over
  the ground. So it ends once its load is 1.3 cables up, climbing for 1.5.
- **Ported** (`HeliPilot::pick_up`, `Flights::pick_up`): result 3 is
  reported to the scripts as done, 4 as failed (inferred from the two
  ways out). `MrxMunitionsPickup` goes home on either, and logs "Pickup
  command failed" on the second.

**Inferred:** the helicopter never steers the hook itself. It hovers over
the target with the cable out, and the winch's own magnet (below) does
the hooking.

### The winch (round 65)

The cable's update, payout, buttons and stretch test are already ported
in `crates/m2-engine/src/winch.rs` and agree with the code (re-checked
this round: links 2 × 0.08 m, at most max(7, trunc(Length × 6.25 + 1)),
autodrop at max(4, trunc(x × 6.25)) links, 6 m/s out and 3 m/s in,
stretch at 4 × or 1.21 × mean squared length, 0.2 s). What follows is the
part the port still lists as not ported. Traced unless marked.

**Rope length.** `Length` (default **5 m**) gives the link count above, so
a default winch hangs 32 links, 5.12 m. Each step's payout adds
trunc(speed × dt ÷ 0.16) links plus a carried fraction (+0x16C).

**Deploying near the ground** (`Winch_AddLinks` 0x821962B8, first links
only). Before the first link goes out it reads the hook model's bounds
(resource 0x42740E1B / 0x5B724250: its field 4 into +0x1F4, else 0.3,
and its field 1 into +0x1F8, else −0.3), finds the winch bone, and casts a ray from **0.1 m
above** the bone straight down to **0.4 + |+0x1F4| + |+0x1F8|** below it
(1.0 m with the defaults), filter 0x023363DA, passing the helicopter's
handle (**Inferred:** so the ray skips it). If
it hits, the winch goes back to retracted (state 0) and nothing goes out.
The first payout always puts out two links.

**Hooking** (`Winch_TryAttach` 0x82195C30, called by the magnet and by
`AttachCargoToWinch`). Only while deployed or deploying (states 1, 2).
The target must:

- have a physics body that is active (its vtable +0xC0 check);
- have no hardpoint keyed **0xD2111B26** (the port's `NOT_CONNECTABLE`);
- have a part with id 0xFFFF / 0xEEEE (its main part).

It then takes, of the target's hardpoints (store 0x83652244), the one
nearest the hook point (0x82196238). With none, it builds a hang point
from the body's transform (`Winch_FallbackHangPoint` 0x82197C28, VMX;
**Open**). It lets go of any old cargo, then joins
(`Winch_AttachCargo` 0x82195E58), which needs **7 or more links out**:

- stores the hang transform (+0x180), the cargo (+0x170) and its part key
  (+0x174);
- tells the player code the offset from the cargo part to the hook point
  (`Winch_PlayerHook`, kind 1);
- puts the end link in the cargo's collision group (its group | 0x1B) and
  refreshes its filter (`HkWorld_UpdateFilterOnEntity` 0x82626948);
- sets the cargo body's +0xC4 flag to 1 and posts event 1 to 0x83232C58.

**Lift. Traced:** there is no lift force on the cargo. The cargo hangs
from the end link by a joint (built in 0x82196BB8, VMX), and the chain of
links carries it. What the helicopter feels comes through the chain. The
links' masses are in `winch.rs`.

**Letting go** (`Winch_ReleaseCargo` 0x82195FF8). It runs when:

- a button drops the cargo;
- the cable stretches for 0.2 s;
- reeling in reaches the autodrop count (`Winch_RemoveLinks` 0x82197360);
- the cargo's body goes inactive, or its hung part (+0x174) is gone.

Each step:

- `Winch_PlayerHook` kind 0 and event 2 to 0x83232C58;
- the cargo's +0xC4 flag back to 0, and its vtable +0x24 is called;
- **if the cargo is a kind-2 body and a player sits in the helicopter**
  (its vtable +0x30, 0x8217DC30, the byte +0x40: below), each of its parts gets Havok property **0x2006 = 120.0**
  (`HkProps_Set` 0x8262BC50 or `HkProps_Add` 0x8262BB10). Property
  0x2006 is a **one-shot collision-size multiplier** (round 67; see below);
- cargo and part key cleared; the end link goes back to its own group
  (+0x158) and is refreshed; the joint is rebuilt; +0x168 (time hung
  empty) goes back to 0.

**Property 0x2006 (round 67).** `Contact_PostCollisionEvent` 0x82162BB8
builds the collision event for each new contact. It is called from
`Contact_Post` 0x821639A4 and from 0x82153238. It does nothing when the
relative-velocity vector's squared length is over 1e16 (0x820F9740) or
when either side has no physics actor. The rest:

- It checks the first body, then the second, for property 0x2006
  (`PhysBody_FindProperty`). The first one that has it gives its value as
  a multiplier, default **1.0**. That actor then loses the property from
  **every** part (`HkProps_Remove` 0x8262BBA0), so it applies once.
- The lookup is skipped when either side is a winch actor (kind 9).
- The event's size is the multiplier × (field +0x2C ÷ the contact count
  × field +0x34) of the contact record, passed to 0x82163B80. The event
  goes to the collision queue 0x8320C6F0.
- That queue feeds the effects (strength 20 or more, [vfx.md](vfx.md))
  and the crash damage (0x8228B5F0: under 5 nothing, else a hundredth of
  the size through the damage table; `crush.rs`).

So a car the winch lets go of has its first contact after the release
(normally its landing) count **120 ×** as big, for both the effects and
the crash damage. Then it is back to normal. **Inferred:** this is how
a car dropped from the winch lands hard enough to wreck itself or what
it lands on. The gate is the helicopter actor's byte +0x40: 0x82185408, which
hears people get in and out, sets it (vtable +0x2C, 0x8217DC38) to whether
anyone in its seats is in the player pool (0x824675F0). So only what a
player's own helicopter drops is marked; a delivery the AI flies is not.

**The magnet** (`Winch_Magnet` 0x82197710): deployed or deploying, no
cargo, **more than 6 links**, and hung empty for **more than 2.0 s**
(+0x168, which counts up only while not retracted and empty). Then a
search (0x82153748) for any body with a shape inside a sphere of **2 x
`MagnetRadius`** about the hook, vehicle or prop alike. One is passed
over if its main body has no mass, it is the helicopter itself, it has
the 0xD2111B26 hardpoint, or it is of kind 4; there is no mass limit.
The nearest hang point within the radius, and on the side away from the
winch, is hooked; else one within 50 x the radius draws the hook (link
0) towards it with **4800 N** for the step. (Traced.)

**The player's button.** `HeliInputCtl_Update` (0x824307C0) reads one
button, the secondary weapon's switch (0xB422F25E): with cargo on it lets
go, else it pays the cable out or reels it in. The game's own hint
(`[Tutorial.Winch]`) names the same control. (Traced)

**Each step** (`Winch_Update` 0x82195780) also does two things through
VMX code. **Open:** when the helicopter's height is under **−5 m**, or
it is deploying empty, and when it is going down (height change ÷ dt
below 0).

## Port checklist (round 65)

1. **Ground check on deploy.** Before the first links, ray down from
   0.1 m above the bone to 1.0 m below (0.4 + 0.3 + 0.3); on a hit stay
   retracted.
2. **Hooking rules.** Need 7+ links, an active body, its main part and no
   0xD2111B26 hardpoint; hang from the nearest hardpoint.
3. **Release.** Clear the cargo. For a car (kind 2) under a qualifying
   helicopter, mark it so its next collision event is 120 × as big, once
   (below).
4. **AI pickup.** Hover with the cable out, let the magnet hook; then
   settle at 1.5 × the wanted height and finish past 1.3 ×.

**Measure:** a unit test with a default winch over flat ground 0.8 m
under the bone: pressing pay-out leaves it retracted; at 1.2 m it
deploys. Today's port deploys at any height.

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
4. **Fuses.** `time`, `proximity`, the obstructed fuse's ray and water
   test, and the lost-target fallback. **Ported**, but for the proximity
   fuse's look ahead ([gap note](gaps/strike-fuses-and-flyby.md)).
5. **Flyby.** Default speed 200; raise the path over what is at the
   start; carry on past the target climbing. **Ported**, with one size for
   every plane ([gap note](gaps/strike-fuses-and-flyby.md)).
6. **Helicopter delivery.** Replace `flights.rs`'s invented flight with
   the hover drop and the drop on the move above, and fly away 1000 m
   once empty.
7. **Helicopter pickup.** As above. **Ported.**
8. **Laser.** Lock at 1.0 s of laser time (not the invented 1.5 s), hand
   the script a target object that follows the beam until release, and
   take the designator away on release after a lock. Sticky designators
   link to the hit part and fire `OnDesignate`.

**Measure:** a unit test with a cone of 10 at speed 40 and cone 30°:
every bomblet's speed is within 34..46 m/s and its tilt within
25.5..34.5°, and they go round evenly (one per 36°, ± a third of that).
Today's port reads it as 40 bomblets at 10 m/s. And a hover-drop test:
the helicopter lets go only within 2 m of the point (measured from which
position is not recorded; the port takes its winch, invented).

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
| 0x822AE888 | `Heli_AvoidBlocked` | Head 10 m ahead while someone holds on or hijacks it |
| 0x822AF900 | `Heli_FlyAway` | Fly 1000 m ahead |
| 0x822D43A8 | `Heli_FlyTo` | Turn and fly to a point |
| 0x822D39F0 | `Heli_HoverAt` | Hover over a point |
| 0x822D3238 | `Heli_PressWinch` | Press the winch action |
| 0x822D35A0 | `Heli_SettleHeight` | Settle at a height |
| 0x82195780 | `Winch_Update` | The winch's physics step |
| 0x82195C30 | `Winch_TryAttach` | Pick a hang point and hook |
| 0x82195E58 | `Winch_AttachCargo` | Join the cargo (7+ links) |
| 0x82195FF8 | `Winch_ReleaseCargo` | Let the cargo go |
| 0x821952E8 | `WinchPhys_Construct` | Build the winch actor |
| 0x82197FC0 | `Winch_Reel` | Pay out or reel in by speed |
| 0x821962B8 | `Winch_AddLinks` | Add links; ground check first |
| 0x82197360 | `Winch_RemoveLinks` | Take links in |
| 0x82197710 | `Winch_Magnet` | Hook after 2 s empty |
| 0x82198308 | `Winch_StretchCheck` | Drop or reel in when stretched |
| 0x82198118 | `Winch_OnAction` | The two winch buttons |
| 0x82197C28 | `Winch_FallbackHangPoint` | Hang point with no hardpoint |
| 0x82626948 | `HkWorld_UpdateFilterOnEntity` | Refresh a body's collision filter |
| 0x8262BC50 | `HkProps_Set` | Set an existing body property |
| 0x8262BB10 | `HkProps_Add` | Add a body property |
| 0x8262BBA0 | `HkProps_Remove` | Remove a body property |
| 0x82162BB8 | `Contact_PostCollisionEvent` | Build and queue a contact's collision event |
| 0x822D3370 | `Heli_SteerYaw` | Yaw input towards a heading |
| 0x8282EEB8 | `MusicDeck_Init` | A deck's start state (fade 1.5 s) |

Already named: `TaskHeliDeliver_Think` 0x822AFA18, `TaskHeliPickup_Think`
0x822AFF88, `TaskHeliLand_Think` 0x822AF3D8, `LaserDesignator_Attach`
0x8228B160, `Designator_Remove` 0x82290D18, `lua_Airstrike_*`.

## Still open

- Where +0xDC (`value`, 0.5 by default) is read; it is likely the drop
  height, not traced.
- `Heli_FlyTo`'s slowing curve (0x822D3CB0, 0x822D40E0).
- `HeliLand` (0x822AF3D8): not read in this round.
- The default flyby template's name (0x8307FF04 reads as empty).
