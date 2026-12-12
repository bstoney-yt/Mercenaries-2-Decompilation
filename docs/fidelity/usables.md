# Usable world objects: mounted guns, doors, ladders, outposts

This page maps the parts of mounted guns, doors, ladders and outposts
that the port does not cite yet, and says where these systems live
(engine code or the game's own scripts).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `usables-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Turret controller fields (`YawMin`, `YawMax`, inertia) | schema 0x823F0998 | `seats.rs`, `tuning.rs` |
| A door's swing and its open/close messages | 0x824182E8, 0x82418480, 0x82418BA0 | `vehicle_door.rs` |
| Ladders (`ControllerLadder`, `bLadder`) | 0x823B1F98, 0x82430EC0 | `player.rs`, `action_prompt.rs` |
| Taking and letting go of a mounted gun | 0x8242E380, 0x8242E268 | see [kit.md](kit.md) |
| Outposts: capture, rushers, defenders, flags | the outpost scripts and natives (`Outpost.CallForRushers`, `RusherGoalFulfilled`) | `m2-game` `api.rs`, `mission.rs` |

## Where outposts and their respawns live

Outpost capture, ownership changes and the faction units sent to an
outpost are run by the game's scripts (the outpost object scripts and
`HUD_objective_outpost` markers), through natives the port already has.
No engine-side outpost system was found: the only engine strings for
them are the HUD's text tags (`[objoutpost`, `[flag...`, 0x8238CCA8).
Traced for the natives; Inferred that nothing else exists, because a
search of the program's strings found no other outpost, capture or
respawn names. Porting outposts means running their scripts, which the
port already does.

## Outpost alerts and reinforcements (round 76)

An outpost's "alert" is not one value. It is four separate mechanisms,
already mapped in other pages and the port. This is the chain end to end:

1. **Soldiers notice her** through their senses: sight, and gunshots
   and explosions heard ([ai-minds.md](ai-minds.md), stimuli in
   [stimuli.md](stimuli.md)). A gunshot is heard with strength
   30 / (d + 30) (`AiMgr_ReadGunshots` 0x822FA410, round 73). Once a
   soldier has someone to fight, he can raise an alarm.
2. **The alarm tower.** A soldier of the tower's faction within 50 m,
   with someone to fight, runs to the tower and raises it (goal
   `triggeralarm`, priority 9.9; `alarm_goal.rs`). Traced.
3. **What the alarm calls** (the `Alarm` object script, From samples;
   `m2-game` `alarm.rs`): it turns on the spawners of every building
   labelled `Occupied` within 100 m of the tower, sounds the siren for
   60 s, and lowers itself when none of those buildings stands. So the
   reinforcements come **out of the nearby occupied buildings**, by
   their own spawners ([spawners.md](spawners.md)).
4. **Occupied buildings also wake on their own** (`DangerousBuilding`
   script, From samples, read in round 76): any loss of health turns
   that building's spawners on (an `ObjectHealth` "<" event), whether or
   not an alarm was raised. A building's radar blip turns from grey to
   red as it turns on. Other `DangerousBuilding`s can be picked to wake
   at random (`TurnOnRandomDB`): they spawn once from the list
   `Spawnlist (VZ Tower)` while she is within 100 m (2D), and their
   ground spawners are switched off. Whether one wakes is a die roll
   weighted by its `Rarity` (Inferred: about 1 in `Rarity`; a negative
   rarity never wakes).
5. **Pursuit** is separate. It comes only from a witness report while
   the faction is at -100 ([factions.md](factions.md),
   `reinforce.rs`): units by the faction's pursuit table, and the pursuit
   helicopter arriving 350 m out and 70 m up.

There is no outpost-wide alert level in the engine. Traced: the only
engine pieces are the alarm flag and its queue (0x822B5490, 0x823976A8),
the alarm goal and the spawners. The rest is the scripts above, which the
port runs.

## No overheating

No schema field, string or constant for heat, overheating or cooling
was found in the program, and the turret schemas read none. Inferred:
mounted guns in the shipped game do not overheat; their limits are the
weapon's magazine and fire rate. Anything the port adds here would be
invented.

## Mounted guns

### Setting up (`Turret_SpawnAll` 0x82401168, `Turret_Create` 0x82273428)

On spawn, every `ControllerTurret` record of an object (table 0x83652054)
gets a 120-byte controller, stored in table 0x83656A90 by the record's
name. Traced:

- The record's angles are converted from degrees to radians (ten of
  them: the yaw and pitch limits, centres and speeds).
- Two flags say whether yaw and pitch are **limited**: a range of under
  360 degrees between the minimum and maximum. A full 360 turns freely.
- The axis choices of the record are packed into bit fields.
- A default of 20 is set at +0x1C (Open: which value).
- **Couplings** (`TurretCoupling`, table 0x83653438, schema 0x823F14D8:
  `PrimaryTurretName`, `SlaveTurretName`, `Type`): a turret named as some
  coupling's slave is marked as a slave; one named as a primary keeps
  the slave's name, and whether the coupling's `Type` is not 0.

### Which turret a weapon belongs to

`WeaponName` → `TurretName` (table 0x83653340, schema 0x823F1598). The
AI, taking a seat's weapon (`AiSeat_UseWeaponChain`, 0x822EE8E8), finds
the turret for it and then walks the coupling chain from turret to
turret, taking each one in turn. Traced.

### AI goal option

A goal table's options `MaintainRotorSpeed` and `LeaveTurretOn` are read
by 0x8230E700 for goal kind 0x11 (both false by default). Traced. Open:
which goal kind 0x11 is (Inferred: leaving a vehicle, given the options).

## Doors in pairs (`DoorCoupling`)

A building or vehicle can couple two doors (table 0x8365214C, schema
0x823ECB90: `PrimaryDoorName`, `SecondaryDoorName`, `SecondaryOpenDelay`,
`PrimaryCloseDelay`). `Door_Create` (0x824180A0) reads it. Traced:

- The **primary** door keeps the secondary and a time (the record's
  fourth value). While the primary opens, once its timer reaches that
  time it sends the secondary the open message, once.
- The **secondary** door keeps the primary and its own close time less
  the record's third value. While the secondary closes, once its timer
  falls to that it sends the primary the close message, once.

So a double gate opens primary first then secondary, and closes
secondary first then primary, overlapping by the two delays. Inferred
from the read order: the third value is `SecondaryOpenDelay` and the
fourth `PrimaryCloseDelay`. Their use reads the other way round from the
names (Open: whether the schema stores them in another order).

- A door of `Type` 0 has its `OpenAngle` turned into radians; other types
  keep the value as it is, and are posed by the other branch of the pose
  (VMX code). Inferred: a sliding door, the value a distance.

## Usable components

Tables, each registered by a small function. Traced:

| Component | Table | Registered by | Notes |
|---|---|---|---|
| `Usable` | 0x83657E90 | 0x823C97C8 | removed with `Usable_Remove` (0x823FED58), which also clears the object's links and stops a sound with key 0x42498680 |
| `AiUnUsable` | 0x836584D0 | 0x823CAB28 | no other reader found |
| `RuntimeSeatPlayerUsable` | 0x83658438 | 0x823CA878 | no other reader found |
| `RuntimeOwnerGuid` | 0x83656708 | 0x823C25B8 | who owns an object (also the thrown items' owner, [kit.md](kit.md)) |

The search for readers matches the two-instruction way the program
builds an address, and can miss other forms, so "no other reader" is
Inferred.

## Port checklist

1. Do not add overheating to mounted guns.
2. Turret limits: yaw or pitch only limited when its range is under 360
   degrees; otherwise free.
3. Turret couplings: a slave turret follows its primary; the AI takes a
   weapon's turret and then its coupled turrets.
4. Door pairs: the primary opens, then at its delay the secondary; the
   secondary closes, then at its delay the primary.
5. Outposts: keep running the outpost scripts; there is no engine-side
   capture or respawn to port.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82401168 | `Turret_SpawnAll` | A controller per `ControllerTurret` |
| 0x82273428 | `Turret_Create` | Radians, limit flags, couplings |
| 0x822EE8E8 | `AiSeat_UseWeaponChain` | AI takes a turret chain |
| 0x8230E700 | `lua_ParseGoal_Kind11` | `MaintainRotorSpeed`, `LeaveTurretOn` |
| 0x824180A0 | `Door_Create` | Door and its coupling |
| 0x823FED58 | `Usable_Remove` | Remove a usable |
| 0x823ECB90 | `Schema_DoorCoupling` | Door pair fields |
| 0x823F14D8 | `Schema_TurretCoupling` | Turret pair fields |
| 0x823F1598 | `Schema_WeaponTurret` | Weapon to turret |
| 0x823E9EC8 | `Schema_AxisController` | Bone axis controller fields (`Min`, `Center`, `Max`, damping, `InAxis`, `OutAxis`) |
| 0x823C97C8, 0x823CAB28, 0x823CA878, 0x823C25B8 | `CompTable_*` | Table registration |

## Still open

- Which value is the default 20 in a turret controller.
- The order of the door coupling's two delays.
- What goal kind 0x11 is.
- The sliding branch of the door pose (VMX).
